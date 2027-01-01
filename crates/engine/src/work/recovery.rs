//! Keeps the lease of a running attempt, and takes over what a crash or a sleep left behind
//! (PLAN section 10).

use super::*;

/// How long a live owner's expired lease must stay expired in this process's
/// steady time before recovery takes it over. `Instant` stands still during sleep,
/// so a lease that ran out while the Mac slept does not count as old right away.
const LEASE_GRACE: Duration = Duration::from_secs(LEASE_S as u64);

/// A lease that was seen over: until when it lasted, and since when it is seen. The first
/// part tells it from a later lease of the same attempt that ran out as well, for example
/// in a second sleep while this process was busy and did not look.
type Seen = (i64, Instant);

/// Whether recovery may take over an unfinished attempt. `alive` is whether the
/// recorded owner still runs, `pid` is this process, `active` are the attempts
/// this process is executing right now, `over` is when this process first saw the
/// lease over, and `now` is this process's steady clock. Pure: no files, no state.
fn should_recover(
    u: &Unfinished,
    alive: bool,
    pid: u32,
    active: &HashSet<i64>,
    over: Option<Instant>,
    now: Instant,
) -> bool {
    let mine = u.owner.pid == pid;
    if mine && active.contains(&u.attempt) {
        return false;
    }
    u.marked
        || mine
        || !alive
        || (u.lease_over
            && over.is_some_and(|since| now.saturating_duration_since(since) >= LEASE_GRACE))
}

/// How often to look at the lease. More often than `RENEW`, so `conyard cancel` is quick.
const LOOK: Duration = Duration::from_millis(100);

/// Keeps one connection and renews with it. After `Unavailable` the connection is
/// dropped so the next look opens a new one; `Ok` and `Lost` leave it alone.
fn renew_or_reopen<Q>(
    mut open: impl FnMut() -> Option<Q>,
    mut renew: impl FnMut(&mut Q) -> Result<i64, RenewError>,
) -> impl FnMut() -> Result<i64, RenewError> {
    let mut queue = None;
    move || {
        if queue.is_none() {
            queue = open();
        }
        let Some(q) = &mut queue else {
            return Err(RenewError::Unavailable(
                "cannot open the task database".into(),
            ));
        };
        let result = renew(q);
        if matches!(result, Err(RenewError::Unavailable(_))) {
            queue = None;
        }
        result
    }
}

/// Minutes the computer slept between two looks, from how many seconds passed on
/// the wall clock and on a clock that stands still while the computer sleeps.
/// Only a gap of more than 60 seconds counts, rounded to whole minutes.
/// Pure: no files, no state.
fn slept_minutes(wall_s: i64, steady_s: i64) -> Option<u64> {
    let extra = wall_s - steady_s;
    (extra > 60).then_some(((extra + 30) / 60) as u64)
}

/// The one history line for a sleep of `minutes` minutes.
fn slept_line(minutes: u64) -> String {
    if minutes == 1 {
        "the computer slept for about 1 minute".into()
    } else {
        format!("the computer slept for about {minutes} minutes")
    }
}

pub(super) fn keep_alive(place: &Place, claim: &Claim, lost: &AtomicBool, done: &AtomicBool) {
    keep_alive_clocks(
        lost,
        done,
        renew_or_reopen(|| Queue::open(&place.conyard_home).ok(), |q| q.renew(claim)),
        unix_now,
        Instant::now,
        thread::sleep,
        |minutes| {
            let mut q = Queue::open(&place.conyard_home)?;
            q.note(claim, "slept", &slept_line(minutes))
        },
    );
}

/// Keeps renewing while `done` is false. A claim the queue no longer owns stops the
/// attempt at once; when the database cannot be reached, keep trying until the lease
/// that was renewed last has run out. Pure when `renew`, `now`, `steady`, `wait` and
/// `note` are.
#[cfg(test)]
fn keep_alive_with(
    lost: &AtomicBool,
    done: &AtomicBool,
    renew: impl FnMut() -> Result<i64, RenewError>,
    now: impl Fn() -> i64,
    mut wait: impl FnMut(Duration),
) {
    let steady = std::cell::Cell::new(Instant::now());
    keep_alive_clocks(
        lost,
        done,
        renew,
        now,
        || steady.get(),
        |asked| {
            steady.set(steady.get() + asked);
            wait(asked);
        },
        |_| Ok(()),
    );
}

/// The same loop with both clocks and the writer of sleep events injected. A renewal
/// comes due when measured steady time reaches `RENEW / 5` after the last one.
fn keep_alive_clocks(
    lost: &AtomicBool,
    done: &AtomicBool,
    mut renew: impl FnMut() -> Result<i64, RenewError>,
    now: impl Fn() -> i64,
    steady: impl Fn() -> Instant,
    mut wait: impl FnMut(Duration),
    mut note: impl FnMut(u64) -> Result<(), String>,
) {
    let mut lease_until = now() + LEASE_S;
    let mut last_renewal = steady();
    let mut sleeps = Vec::new();
    while !done.load(Ordering::Relaxed) {
        let wall = now();
        let steady_at = steady();
        wait(LOOK);
        let at = steady();
        let steady_s = at.saturating_duration_since(steady_at).as_secs() as i64;
        if let Some(minutes) = slept_minutes(now() - wall, steady_s) {
            sleeps.push(minutes);
        }
        if at.saturating_duration_since(last_renewal) < RENEW / 5 {
            continue;
        }
        last_renewal = at;
        let stop = match renew() {
            Ok(until) => {
                lease_until = until;
                for minutes in sleeps.drain(..) {
                    // Writing history never stops the attempt.
                    let _ = note(minutes);
                }
                false
            }
            Err(RenewError::Lost(_)) => true,
            Err(RenewError::Unavailable(_)) => now() >= lease_until,
        };
        if stop && !done.load(Ordering::Relaxed) {
            lost.store(true, Ordering::Relaxed);
            return;
        }
    }
}

/// Finds attempts whose Conyard is gone, or whose result this process could not
/// save, and makes their tasks ready to run again.
pub(super) fn recover(
    place: &Place,
    queue: &mut Queue,
    over: &mut HashMap<i64, Seen>,
) -> Result<(), String> {
    recover_with(place, queue, process::started, over)
}

/// The same recovery with an injected way to read a process start time.
/// `over` remembers since when this process saw each attempt's lease over.
pub(super) fn recover_with(
    place: &Place,
    queue: &mut Queue,
    started: impl Fn(u32) -> Option<String>,
    over: &mut HashMap<i64, Seen>,
) -> Result<(), String> {
    let now = Instant::now();
    let active = executing().lock().unwrap_or_else(|e| e.into_inner());
    let unfinished = queue.unfinished()?;
    let seen: HashSet<i64> = unfinished.iter().map(|u| u.attempt).collect();
    over.retain(|attempt, _| seen.contains(attempt));
    for u in unfinished {
        let alive = started(u.owner.pid).as_ref() == Some(&u.owner.started);
        if u.lease_over && alive {
            let seen = over.entry(u.attempt).or_insert((u.lease_until, now));
            if seen.0 != u.lease_until {
                *seen = (u.lease_until, now);
            }
        } else {
            over.remove(&u.attempt);
        }
        if !should_recover(
            &u,
            alive,
            std::process::id(),
            &active,
            over.get(&u.attempt).map(|seen| seen.1),
            now,
        ) {
            continue;
        }
        over.remove(&u.attempt);
        // First the database, so that a late result cannot count any more.
        if !u.marked && !queue.mark_interrupted(u.attempt, u.lease_until)? {
            continue;
        }
        let run_dir = place.run_dir(u.task, u.n);
        let list = run_dir.join(runner::FAMILY);
        if let Ok(mut family) = Family::load(&list) {
            if !family.stop(None) {
                return Err(format!(
                    "a process of task {} could not be stopped. See {}",
                    u.task,
                    list.display()
                ));
            }
            let _ = fs::remove_file(&list);
        }
        let work = place.work_dir(u.task, u.n);
        let patch = run_dir.join(run::PATCH);
        if work.join("files").is_dir() {
            // Unfinished work is kept for the user, but it never counts as a result.
            let _ = Workspace::reopen(&work, &u.base_sha).collect(&patch);
        }
        let saved = fs::metadata(&patch).is_ok_and(|m| m.len() > 0);
        let patch = saved.then(|| patch.display().to_string());
        queue.after_interruption(u.task, u.attempt, patch.as_deref())?;
        println!(
            "Task {} was interrupted and is now {}.",
            u.task,
            queue.task(u.task)?.state.name()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{super::tests::*, *};
    use std::cell::Cell;

    #[test]
    fn recovery_leaves_executing_and_live_other_attempts_alone() {
        let pid = std::process::id();
        let own = own_owner();
        let other = Owner {
            pid: 1,
            started: "x".into(),
        };
        let active: HashSet<i64> = [7].into_iter().collect();
        let none = HashSet::new();
        for (owner, alive, lease_over, marked, busy, want) in [
            (&own, true, false, false, &active, false),
            (&own, true, true, true, &active, false),
            (&own, true, false, false, &none, true),
            (&other, true, false, false, &none, false),
            (&other, true, true, false, &none, true),
            (&other, false, false, false, &none, true),
        ] {
            let u = Unfinished {
                task: 1,
                attempt: 7,
                n: 1,
                base_sha: "sha".into(),
                owner: owner.clone(),
                lease_until: 0,
                lease_over,
                marked,
            };
            assert_eq!(
                should_recover(
                    &u,
                    alive,
                    pid,
                    busy,
                    Some(Instant::now()),
                    Instant::now() + LEASE_GRACE
                ),
                want
            );
        }
        assert!(!cannot_save("attempt 1 of task 2 no longer counts"));
        assert!(cannot_save("the task database failed: database is locked"));
    }

    /// Makes an attempt's lease expired without waiting for real time.
    fn expire_lease(f: &Fixture) {
        f.queue
            .db
            .execute("UPDATE attempts SET lease_until = 0", [])
            .unwrap();
    }

    #[test]
    fn a_live_owner_needs_its_over_lease_seen_for_lease_s() {
        let pid = std::process::id();
        let other = Owner {
            pid: 1,
            started: "x".into(),
        };
        let none = HashSet::new();
        let now = Instant::now();
        let grace = Duration::from_secs(LEASE_S as u64);
        for (alive, lease_over, marked, seen, want) in [
            (false, true, false, None, true),
            (true, true, false, None, false),
            (true, true, false, Some(now), false),
            (
                true,
                true,
                false,
                Some(now - grace + Duration::from_secs(1)),
                false,
            ),
            (true, true, false, Some(now - grace), true),
            (true, true, true, None, true),
            (true, false, false, Some(now - grace), false),
        ] {
            let u = Unfinished {
                task: 1,
                attempt: 7,
                n: 1,
                base_sha: "sha".into(),
                owner: other.clone(),
                lease_until: 0,
                lease_over,
                marked,
            };
            assert_eq!(should_recover(&u, alive, pid, &none, seen, now), want);
        }
    }

    #[test]
    fn recovery_takes_a_live_owners_lease_only_after_the_grace() {
        let mut f = Fixture::new();
        let id = f.add("over lease");
        let c = f.claim(id);
        expire_lease(&f);
        let mut over = HashMap::new();
        recover_with(&f.place, &mut f.queue, live_own, &mut over).unwrap();
        assert_eq!(
            over.len(),
            1,
            "recovery remembers when it saw the lease over"
        );
        assert_eq!(f.queue.task(id).unwrap().state, State::Running);

        let (lease, seen) = over.get(&c.attempt).copied().unwrap();
        over.insert(
            c.attempt,
            (lease, seen - Duration::from_secs(LEASE_S as u64)),
        );
        recover_with(&f.place, &mut f.queue, live_own, &mut over).unwrap();
        assert_eq!(f.queue.task(id).unwrap().state, State::Queued);
        assert_eq!(attempt_state(&f, id, 1), "interrupted");
        assert!(over.is_empty(), "a recovered attempt is forgotten");
    }

    #[test]
    fn a_renewed_or_gone_attempt_is_forgotten() {
        let mut f = Fixture::new();
        let id = f.add("renewed");
        let c = f.claim(id);
        expire_lease(&f);
        let mut over = HashMap::new();
        recover_with(&f.place, &mut f.queue, live_own, &mut over).unwrap();
        assert_eq!(over.len(), 1);

        f.queue.renew(&c).unwrap();
        recover_with(&f.place, &mut f.queue, live_own, &mut over).unwrap();
        assert!(over.is_empty(), "a renewed lease is forgotten");

        // Running out again starts a fresh grace.
        expire_lease(&f);
        recover_with(&f.place, &mut f.queue, live_own, &mut over).unwrap();
        assert_eq!(over.len(), 1);
        assert_eq!(f.queue.task(id).unwrap().state, State::Running);

        f.queue.renew(&c).unwrap();
        f.queue
            .finish(
                &c,
                &Ending {
                    state: State::NeedsYou,
                    reason: None,
                    session: None,
                    patch: None,
                    tokens_in: 0,
                    tokens_out: 0,
                },
            )
            .unwrap();
        recover_with(&f.place, &mut f.queue, live_own, &mut over).unwrap();
        assert!(over.is_empty(), "an attempt that ended is forgotten");
    }

    #[test]
    fn a_second_sleep_that_nobody_watched_starts_the_grace_again() {
        let mut f = Fixture::new();
        let id = f.add("two sleeps");
        let c = f.claim(id);
        let expire = |f: &Fixture, at: i64| {
            let sql = "UPDATE attempts SET lease_until = ?1";
            f.queue.db.execute(sql, [at]).unwrap();
        };
        let mut over = HashMap::new();
        expire(&f, 100);
        recover_with(&f.place, &mut f.queue, live_own, &mut over).unwrap();
        // Then this process was busy for long. Meanwhile the owner renewed its lease, and
        // the computer slept again.
        let long_ago = Instant::now() - LEASE_GRACE;
        over.insert(c.attempt, (100, long_ago));
        expire(&f, 200);
        recover_with(&f.place, &mut f.queue, live_own, &mut over).unwrap();
        assert_eq!(f.queue.task(id).unwrap().state, State::Running);
        assert_eq!(over.get(&c.attempt).unwrap().0, 200);
        assert!(over.get(&c.attempt).unwrap().1 > long_ago);
    }

    #[test]
    fn a_dead_owner_is_taken_at_once() {
        let mut f = Fixture::new();
        let id = f.add("dead owner");
        f.claim(id);
        expire_lease(&f);
        let mut over = HashMap::new();
        recover_with(&f.place, &mut f.queue, |_| None, &mut over).unwrap();
        assert_eq!(f.queue.task(id).unwrap().state, State::Queued);
        assert_eq!(attempt_state(&f, id, 1), "interrupted");
        assert!(over.is_empty());
    }

    /// Runs keep_alive with a clock that moves `tick_s` seconds per look, and ends
    /// the attempt after `looks` looks so no test waits for real time.
    fn keeping_alive(
        mut renew: impl FnMut() -> Result<i64, RenewError>,
        looks: usize,
        tick_s: i64,
    ) -> (bool, bool, usize) {
        let (lost, done) = (AtomicBool::new(false), AtomicBool::new(false));
        let clock = Cell::new(1000);
        let mut left = looks;
        let mut calls = 0;
        keep_alive_with(
            &lost,
            &done,
            || {
                calls += 1;
                renew()
            },
            || clock.get(),
            |_| {
                clock.set(clock.get() + tick_s);
                left -= 1;
                if left == 0 {
                    done.store(true, Ordering::Relaxed);
                }
            },
        );
        (
            lost.load(Ordering::Relaxed),
            done.load(Ordering::Relaxed),
            calls,
        )
    }

    #[test]
    fn a_cancelled_claim_stops_the_attempt_at_the_first_look() {
        let mut f = Fixture::new();
        let id = f.add("cancelled");
        let c = f.claim(id);
        f.queue.decide(id, State::Cancelled, None).unwrap();
        // Twenty looks with no clock advance: the lease has not run out.
        let (lost, done, calls) = keeping_alive(|| f.queue.renew(&c), 25, 0);
        assert!(lost && !done);
        assert_eq!(calls, 1);
    }

    #[test]
    fn one_failed_renewal_followed_by_a_good_one_changes_nothing() {
        let mut calls = 0;
        let (lost, done, renews) = keeping_alive(
            || {
                calls += 1;
                if calls == 1 {
                    Err(RenewError::Unavailable(
                        "the task database failed: locked".into(),
                    ))
                } else {
                    Ok(1000 + calls * 20 + LEASE_S)
                }
            },
            95,
            1,
        );
        assert!(!lost && done, "the attempt goes on");
        assert_eq!(renews, 4);
    }

    #[test]
    fn failed_renewals_until_the_lease_ends_stop_the_attempt() {
        let (lost, done, calls) = keeping_alive(
            || {
                Err(RenewError::Unavailable(
                    "the task database failed: locked".into(),
                ))
            },
            100,
            1,
        );
        // The first try at 1020 goes on; at 1040 the lease is over and it stops.
        assert!(lost && !done);
        assert_eq!(calls, 2);
    }

    #[test]
    fn only_the_last_renewed_lease_decides_when_failures_stop_it() {
        let mut calls = 0;
        let (lost, done, renews) = keeping_alive(
            || {
                calls += 1;
                if calls == 1 {
                    Ok(1080)
                } else {
                    Err(RenewError::Unavailable(
                        "the task database failed: locked".into(),
                    ))
                }
            },
            100,
            1,
        );
        // The last good renewal set the lease until 1080; failures stop it there.
        assert!(lost && !done);
        assert_eq!(renews, 4);
    }

    #[test]
    fn only_an_unavailable_renewal_drops_the_connection_and_reopens() {
        struct Connection(std::rc::Rc<Cell<usize>>);
        impl Drop for Connection {
            fn drop(&mut self) {
                self.0.set(self.0.get() + 1);
            }
        }
        let (opens, drops) = (Cell::new(0), std::rc::Rc::new(Cell::new(0)));
        let mut calls = 0;
        let mut renew = renew_or_reopen(
            || {
                opens.set(opens.get() + 1);
                Some(Connection(drops.clone()))
            },
            |_| {
                calls += 1;
                match calls {
                    3 => Err(RenewError::Unavailable("database is locked".into())),
                    6 => Err(RenewError::Lost("the claim is gone".into())),
                    _ => Ok(1100),
                }
            },
        );
        let seen: Vec<_> = (0..7)
            .map(|_| {
                let err = renew().is_err();
                (opens.get(), err)
            })
            .collect();
        assert_eq!(
            seen,
            [
                (1, false),
                (1, false),
                (1, true),
                (2, false),
                (2, false),
                (2, true),
                (2, false),
            ]
        );
        assert_eq!(drops.get(), 1, "only the broken connection was dropped");
    }

    /// Runs the keep_alive loop with an injected wall and steady clock. `advance`
    /// gives the seconds each clock moves on one look; the other looks move two
    /// seconds on both. Returns whether the attempt was lost, finished, and the
    /// minutes of every sleep event.
    fn keeping_alive_with_sleep(
        mut renew: impl FnMut() -> Result<i64, RenewError>,
        looks: usize,
        advance: impl Fn(usize) -> (i64, i64),
    ) -> (bool, bool, Vec<u64>) {
        let (lost, done) = (AtomicBool::new(false), AtomicBool::new(false));
        let wall = Cell::new(1000);
        let steady = Cell::new(std::time::Instant::now());
        let mut left = looks;
        let mut look = 0;
        let mut notes = Vec::new();
        keep_alive_clocks(
            &lost,
            &done,
            &mut renew,
            || wall.get(),
            || steady.get(),
            |_| {
                let (w, s) = advance(look);
                look += 1;
                wall.set(wall.get() + w);
                steady.set(steady.get() + Duration::from_secs(s.max(0) as u64));
                left -= 1;
                if left == 0 {
                    done.store(true, Ordering::Relaxed);
                }
            },
            |minutes| {
                notes.push(minutes);
                Ok(())
            },
        );
        (
            lost.load(Ordering::Relaxed),
            done.load(Ordering::Relaxed),
            notes,
        )
    }

    #[test]
    fn no_sleep_gives_no_event() {
        assert_eq!(slept_minutes(2, 2), None);
        assert_eq!(slept_minutes(60, 0), None);
        let (lost, done, notes) = keeping_alive_with_sleep(|| Ok(1300), 45, |_| (2, 2));
        assert!(!lost && done);
        assert!(notes.is_empty());
    }

    #[test]
    fn twelve_minutes_of_sleep_is_one_event() {
        assert_eq!(slept_minutes(722, 2), Some(12));
        assert_eq!(slept_line(12), "the computer slept for about 12 minutes");
        assert_eq!(slept_line(1), "the computer slept for about 1 minute");
        let (lost, done, notes) = keeping_alive_with_sleep(
            || Ok(1300),
            45,
            |look| if look == 5 { (722, 2) } else { (2, 2) },
        );
        assert!(!lost && done);
        assert_eq!(notes, [12]);
    }

    #[test]
    fn two_sleeps_give_two_events() {
        let (lost, done, notes) = keeping_alive_with_sleep(
            || Ok(1300),
            85,
            |look| match look {
                5 => (722, 2),
                45 => (182, 2),
                _ => (2, 2),
            },
        );
        assert!(!lost && done);
        assert_eq!(notes, [12, 3]);
    }

    #[test]
    fn a_small_jump_of_the_clock_is_not_a_sleep() {
        assert_eq!(slept_minutes(20, 0), None);
        assert_eq!(slept_minutes(62, 2), None);
        assert_eq!(slept_minutes(61, 0), Some(1));
        let (lost, done, notes) = keeping_alive_with_sleep(
            || Ok(1300),
            45,
            |look| if look == 5 { (30, 0) } else { (2, 2) },
        );
        assert!(!lost && done);
        assert!(notes.is_empty());
    }

    #[test]
    fn an_error_while_writing_a_sleep_never_stops_the_attempt() {
        let (lost, done) = (AtomicBool::new(false), AtomicBool::new(false));
        let wall = Cell::new(1000);
        let steady = Cell::new(std::time::Instant::now());
        let mut left = 25;
        let mut renews = 0;
        keep_alive_clocks(
            &lost,
            &done,
            || {
                renews += 1;
                Ok(1300)
            },
            || wall.get(),
            || steady.get(),
            |_| {
                if left == 20 {
                    wall.set(wall.get() + 720);
                } else {
                    wall.set(wall.get() + 2);
                    steady.set(steady.get() + LOOK);
                }
                left -= 1;
                if left == 0 {
                    done.store(true, Ordering::Relaxed);
                }
            },
            |_| Err("cannot write history".into()),
        );
        assert!(!lost.load(Ordering::Relaxed) && done.load(Ordering::Relaxed));
        assert_eq!(renews, 1);
    }

    /// Each wait costs five seconds of steady time, so every round renews the lease.
    #[test]
    fn a_wait_of_five_seconds_renews_the_lease_in_every_round() {
        let (lost, done) = (AtomicBool::new(false), AtomicBool::new(false));
        let wall = Cell::new(1000);
        let steady = Cell::new(std::time::Instant::now());
        let mut left = 25;
        let mut renews = 0;
        keep_alive_clocks(
            &lost,
            &done,
            || {
                renews += 1;
                Ok(1300)
            },
            || wall.get(),
            || steady.get(),
            |_| {
                wall.set(wall.get() + 2);
                steady.set(steady.get() + Duration::from_secs(5));
                left -= 1;
                if left == 0 {
                    done.store(true, Ordering::Relaxed);
                }
            },
            |_| Ok(()),
        );
        assert!(!lost.load(Ordering::Relaxed) && done.load(Ordering::Relaxed));
        assert_eq!(renews, 25);
    }

    #[test]
    fn a_sleep_is_a_slept_event_in_the_history() {
        let mut f = Fixture::new();
        let id = f.add("slept");
        let c = f.claim(id);
        let (lost, done) = (AtomicBool::new(false), AtomicBool::new(false));
        let wall = Cell::new(1000);
        let steady = Cell::new(std::time::Instant::now());
        let queue = RefCell::new(&mut f.queue);
        let mut left = 25;
        keep_alive_clocks(
            &lost,
            &done,
            || queue.borrow_mut().renew(&c),
            || wall.get(),
            || steady.get(),
            |_| {
                if left == 20 {
                    wall.set(wall.get() + 720);
                } else {
                    wall.set(wall.get() + 2);
                    steady.set(steady.get() + Duration::from_secs(2));
                }
                left -= 1;
                if left == 0 {
                    done.store(true, Ordering::Relaxed);
                }
            },
            |m| queue.borrow_mut().note(&c, "slept", &slept_line(m)),
        );
        assert!(!lost.load(Ordering::Relaxed) && done.load(Ordering::Relaxed));
        let events = f.queue.events(id).unwrap();
        let slept: Vec<&str> = events
            .iter()
            .filter(|(_, kind, _)| kind == "slept")
            .map(|(_, _, data)| data.as_str())
            .collect();
        assert_eq!(slept, ["the computer slept for about 12 minutes"]);
    }
}
