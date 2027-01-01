# Troubleshooting

What the common messages mean and what to do. `conyard show <id>` shows the
reason and the logs of a task; `conyard list --open` lists the ones waiting.

## The checks already fail before any change

Conyard runs the project's checks on untouched code first. When they fail,
nothing is started and no model is used.

- Run `conyard check` to see the failure yourself.
- Fix `checks` or `test_format` in `.conyard/project.toml`, then `conyard enable`.
- When the checks pass, run `conyard retry <id>`.

## No test names could be read

The baseline run read no test names, so Conyard cannot compare them later.
The message says unittest and pytest need `-v` in the check.

- Add `-v` to the check command in `.conyard/project.toml`.
- Confirm with `conyard check`; it prints how many tests pass.
- Then `conyard retry <id>`.

## A check wrote too much

A check that writes more than 64 MB is stopped, so that a loop that prints cannot fill the
memory of the computer. Only the beginning of its output is kept.

- Look at the end of the kept output: it shows what was printed again and again.
- When a check needs that much output, let it write to a file and print a summary.

## The agent reached its time limit

The run lasted longer than the worker's limit, `time_limit_s` in
`~/.conyard/settings.toml` (900 s, or 2400 s for a local model). The
unfinished work is kept in the run folder, but never offered as a result.

- Raise `time_limit_s` for that worker in `~/.conyard/settings.toml`.
- `conyard show <id>` shows the steps it reached.
- `conyard retry <id>` runs it again.

## The agent stopped answering

The agent gave no output for longer than the worker's silence limit,
`silence_s` in `~/.conyard/settings.toml` (180 s, or 900 s for a local model).

- Run `conyard doctor` to test the model.
- A local model that is switched off is skipped; switch it on, or pick another
  approved worker: `conyard run task.toml --worker NAME`.
- `conyard retry <id>` once the model answers.

## A file is outside the task's paths

A changed file is not named in the task's `paths`. New files that match the
project's `tests` patterns are allowed even outside `paths`.

- `conyard show <id>` names the file that broke the rule.
- If the change is right, widen `paths` in the task file, `conyard cancel <id>`,
  and add the task again with `conyard add task.toml`.

## A file is an existing test the task does not name

The agent changed a test file that already existed and that the contract does
not name. Existing tests may change only when the task names them.

- `conyard show <id>` names the test that changed.
- If the change is right, put the test file in `paths` in the task file,
  `conyard cancel <id>`, then `conyard add task.toml` again.
- Otherwise `conyard retry <id>` gives the agent one more turn.

## The change has N lines, the limit is M

The change adds and removes more lines than `max_diff_lines` in
`.conyard/project.toml` (400 by default). With `max_test_lines` the files of tests
have a limit of their own; tests inside a code file count as code.

- Split the task into smaller ones and add each with `conyard add task.toml -p 1`.
- Or raise the limit that the message speaks of, `max_diff_lines` or for tests
  `max_test_lines`, in `.conyard/project.toml` and approve it again
  with `conyard enable`.

## No approved model can work now

No approved worker can take the task: none is approved, or the only local
model does not answer.

- `conyard setup` chooses which models may run.
- `conyard doctor` proves a chosen model answers.
- Then `conyard retry <id>`, or `conyard run task.toml --worker NAME`.

## A worker does not answer and the task tries again later

Conyard asked a worker and got no answer. It prints `… does not answer. Is it
running?` with the worker's name, or `no worker answers. Is it running?` when
the task names no worker, then puts the task back in the queue. Only a
worker on the local machine is asked; a hosted model counts as ready. The task
waits: from 1 minute, doubling to at most 30 minutes. It is tried again only
while a worker keeps running, so use `conyard work --watch`; a plain
`conyard work` ends when nothing is ready. Each try prints one line saying the task tries again in N minutes.
After 8 tries in a row Conyard stops and repeats the reason with `; tried 8
times in a row, so check the connection and retry`.

- Run `conyard doctor` to prove the worker answers.
- With `conyard work --watch` running, the waiting task then starts by itself.
  Otherwise run `conyard work` again after the wait.
- After the give-up line: check the connection, then `conyard retry <id>`.

## Conyard was updated. This worker ends, start it again.

An older worker found the database was made by a newer Conyard. It refuses to
take tasks from a newer database, prints this line and ends at once. The task
it held goes back to the queue, so a newer worker can take it.

- Run the newer Conyard; the old copy cannot work on this database.
- Start it again with `conyard work`.

## The task database was made by a newer Conyard

Opening the task database failed: its version is newer than this Conyard, so
the old code cannot read it and will not change it. Any command that opens the
database can show this; it is the same situation as the section above, seen
outside `conyard work`.

- Run the newer Conyard instead; the old copy stays unused on this database.

## Another Conyard is publishing task

`conyard publish` found another Conyard already publishing the task, and prints
`Another Conyard is publishing task <id>.` Nothing is wrong: that other Conyard
holds the task and records the pull request address itself.

- Do nothing; the other Conyard finishes the publish.
- `conyard show <id>` later shows the pull request address.

## A queued card that says it waits

A queued card shows one quiet line for its wait:

- `waits for #N (name)`: task #N is running, checking or in review and holds a
  file this task shares; the name shown is that file. The task takes its turn
  when #N ends.
- `waits for issue #N`: the task names issue #N and it is not merged yet. It
  takes its turn once that issue merges.
- `waits for a merge, 5 results of this project wait for review`: no new task of the
  project starts before fewer results wait, so merge or close some. Only a
  new task that you start with `conyard run FILE` does not wait. The limit is `results_waiting` under `[work]` in `~/.conyard/settings.toml`.
- `waits for a free worker`: no file is held; the task waits for a worker.
  Run `conyard work`, or approve another worker with `conyard setup`.

None of these lines needs a fix by itself. A postponed task shows its own line
with the time and the reason instead of these words.

## The checks wait until others on this computer are done.

Every Conyard program on this computer shares a few places for running checks.
When all places are taken, the task waits and prints this line once. The
waiting time does not count as the agent's time limit. The number of places is
`checks_at_once` under `[work]` in `~/.conyard/settings.toml`; its default is a
quarter of the processors, at least 1.

- Nothing is wrong; the task starts when a place is free.
- Raise `checks_at_once` when the computer stays idle while checks wait; lower
  it when several checks at once make the computer too busy.

## Files of the project changed while the checks ran

The project's check command wrote files inside the project that the baseline
run did not write. Conyard refuses the result, names the files, and gives the
agent one more turn. Files the checks only update as lock files are allowed
and only flagged.

- Make the check command write its output into the temp folder it runs with,
  not into the project tree.
- Fix `checks` in `.conyard/project.toml`, then `conyard enable`.
- `conyard retry <id>` runs the task again.

## A worker may not start: switched off, ended or over budget

A limit on a worker stops it from starting a task. The reason reads
`it is switched off` (or the reason given with `--off`), `the worker ended on
YYYY-MM-DD`, `the request budget of N is reached` or `the token budget of N is
reached`. The task stays queued with the reason, Conyard prints `Task N tries
again in 1 min because <reason>.`, and it looks again after the pause, never
giving up. Limits do not stop a task already running; a budget counts the use
of the last 30 days.

A task that names no worker goes through the approved workers in the order of
`settings.toml`. It skips such a worker, also one that rests, and waits only when none is
left, with the reason of the first. At a worker that Conyard switched off after a refused
key or for an empty account it stops and waits, as the sections below say.

- `conyard worker NAME` shows the switch, end date and budget of one worker.
- Switch it on with `conyard worker NAME --on`; set new limits with `--until`,
  `--requests` or `--tokens`; remove all limits with `--clear`.
- While a limit stands, the queued task tries again by itself after the pause.

## The provider asked to slow down

The provider refused the call because it was asked too fast. Conyard puts the
task back in the queue and tries again by itself: 1 minute, doubling to at most
30 minutes, printing `Task N tries again in M min because the provider asked to
slow down.` After 8 tries in a row it stops with `NEEDS YOU: the provider asked
to slow down; tried 8 times in a row, so check the connection and retry`.

- Nothing at first; the task retries by itself while a worker runs.
- With `conyard work --watch` running it starts by itself; otherwise run
  `conyard work` again after the wait.
- After the give-up line: `conyard doctor`, then `conyard retry <id>`.

## The provider refused its key or login

The provider turned the call down because the worker's key or sign-in was refused:
the status is 401 or 403, or its message speaks of an API key, a credential, an
authentication or an access that is forbidden. Conyard switches that worker off, printing `the provider refused its
key or login; switch it on again with conyard worker NAME --on`, and keeps the task
it held in the queue with the same reason. The queue looks at the task again
every minute. A task that names this worker keeps the reason until the worker is on
again. One that names none waits too: `conyard work` does not give it to a worker that
comes later in `settings.toml`, because that one may cost more. One that comes earlier
and is free again can take it, and so can a `conyard work --only OTHER` that runs for
another worker.

- Store the key again with `conyard key add`, or sign in again for a worker that signs in by itself.
- Test the worker with `conyard doctor --worker NAME`.
- Then switch it on with `conyard worker NAME --on`. A task that still
  waits then starts by itself.

## The provider says there is no money left

The provider refused the call because the account has nothing to pay with: the
status is 402, or its message speaks of a credit, a balance or billing. Conyard
switches that worker off with `the provider says there is no money left; switch it
on again with conyard worker NAME --on`, and the task it held stays queued with that
reason. When it names no worker, it waits in the same way as after a refused key.

- Add credits at the provider.
- Then switch it on with `conyard worker NAME --on`; the waiting task starts by itself.
- `conyard worker NAME` shows the switch and the reason.

## Its plan is used up, it rests until the provider works again

The provider said the plan is used up: a quota, or a daily, weekly or monthly limit
is reached. The worker then rests and starts no new task while the rest stands, and
the reason reads `its plan is used up, it rests until the provider works again`, and
after the next look `its plan is used up, it rests until YYYY-MM-DD HH:MM UTC`.

- `conyard worker NAME` shows the rest as `rests until: YYYY-MM-DD HH:MM UTC`
  while it stands; `--on` or `--clear` ends it early.
- Do nothing: the task waits in the queue, and Conyard looks at it again after the
  pause and starts it once the rest ends.
- A `conyard work --only OTHER` for another worker may take the task when it names none.
- The rest ends when the provider works again, after at least five minutes and at most
  seven days; without a
  time from the provider, or with one more than five minutes in the past, the worker rests for an hour. It
  needs no clearing. When the provider still refuses, the next try is refused again and
  the worker rests once more.

## A path in `paths` is not a valid pattern

Adding the task failed with ``the path "…" in `paths` cannot match a file of
the project: it is not a valid pattern``. The entry has broken pattern syntax.
A pattern is a plain relative path, `*` inside one folder, `**` across folders,
or `dir/` for all of a folder.

- Fix the entry in `paths` in the task file.
- Add the task again with `conyard add task.toml`.

## A task waits for issue #N

The issue named in the task's `after` is not done yet, so the task stays
queued. It can start only when that issue is merged by Conyard or closed as
completed on GitHub.

- Merge that issue by Conyard, or close the GitHub issue as completed.
- Run `conyard sync`; it looks at once and records the issue as done, so the
  waiting task can then start.

## No worker is working:

This line on the board appears when no task is running or checking, and the
words after the colon say why nothing starts. That reason can be results
waiting for review, no task ready to start, or queued tasks waiting for a
limit, an earlier issue or files that another task changes.

- Act on the reason after the colon on the board, such as reviewing the
  waiting results or waiting for the limit, issue or files it names.
- When a task could start but no worker took it, run `conyard work` so a
  worker can take it.

## In the history: the computer slept for about N minutes

During an attempt, this line is written to the task history when the computer
sleeps and the wall clock jumps by more than a minute. The attempt goes on
by itself when the computer wakes, so no action is needed for the sleep.

- Do nothing; the attempt goes on by itself after the computer wakes, and
  the slept line stays in the history as a note.
- `conyard show <id>` shows the line in the history.

## Your checked-out commit ... is not part of this check.

`conyard check` prints this line when the checked-out commit differs from
the base commit it checks. The check runs on a clean copy of the main
branch, so commits on another branch are not included in its result.

- Check out the commit named in the first `Checking ...` line, then run
  `conyard check` again.
- Merge your commits into the checked branch first if you want them checked.
