# Plan for Conyard's own agent

Status: **agreed**, steps A and B come first. Nothing else is built yet. Epic: [#283]. The benchmark is [#492].

Today another program talks to the model, runs its tools and shortens the conversation. This plan replaces that program step by step. Conyard's proof does not change: an agent proposes, Conyard decides.

## 1. Why, and what not to expect

From the recorded attempts of this project:

| Seen | Meaning |
|---|---|
| The start of a conversation is small already | A shorter system prompt alone saves little |
| Most text comes from reading whole files and from long check output | Better tools save more than better words |
| Failed attempts need about twice as many steps and several times the tokens of good ones | Noticing trouble early saves the most |
| A file outside the task is refused only at the end | The tool can say so at the first edit |
| The project has no map and no notes yet | Every attempt starts by searching. This can be fixed now, with any agent |

Also: Conyard cannot see today what is left of a plan or why a conversation was cut, and the locked agent needs the network and a lent login.

**Not a goal:** a chat program for people, plugins, many model interfaces, or running any shell command.

## 2. Shape

```text
Conyard (trusted, holds the key)              Tool lock (no network, no key)
  loop: ask model -> tool calls  --JSON lines-->  read, outline, search, edit, write
  limits, log, retries           <--results-----  only inside the copy of the project
  check: Conyard's own check lock, as today
```

- **The loop is part of Conyard.** It asks the model, passes tool calls on, counts and stops. Only this side has the key and the network.
- **The tools run in their own process inside a new, tighter lock.** Model text decides which file is opened, so that code gets no network, no login and no way out, even if it has a bug.
- **One seam.** `run.rs` knows only "start" and "go on". The other program and our agent stand behind it, and a worker chooses with one setting. Nothing is removed until section 6 says so.
- **The same log.** Our agent writes the event lines that the board, the usage page and the history read already.

This removes the network and the lent login from the agent's lock, which is where several known risks come from.

## 3. Tools

| Tool | Rule |
|---|---|
| `read(path, from, lines)` | At most 200 lines at a time, with line numbers; says how many there are |
| `outline(path)` | Names and lines of functions and types, instead of reading a large file |
| `search(text, where)` | At most 50 hits, one line each, and the number of the rest |
| `edit(path, old, new)` | `old` must match exactly once. Refused at once outside the paths of the task, on protected files and on tests the task does not name |
| `write(path, text)` | New files only, with the same rules |
| `check()` | The first errors in full, the rest as a count. No other commands |
| `done(text)` | Ends the turn. Conyard then proves the result as today |

An error of a tool says what to do instead. The verifier still checks every rule again at the end, because the tools only help and do not prove.

## 4. The conversation

1. **Start:** rules, the task, the matching parts of the project's map and notes, and an outline of the files in the task. A fixed order, so that providers can reuse what they read before.
2. **Budget:** each worker has a size for its context in the settings. At 70% old tool results are replaced by one line, "left out, read it again if needed". That happens rarely and in one large step, because each change makes the provider read everything again.
3. **Never left out:** rules, task, own edits, the last check, the last few steps.
4. **Trouble:** the same call with the same result three times, no edit after a third of the budget, or the same check error after three repairs. The first time the agent gets one clear hint. The second time the attempt ends with that reason.
5. **Repair after proof:** the same conversation goes on with the reason, as today.
6. **Provider errors:** `refusal.rs` decides: wait and repeat, postpone the task, or ask the user. A broken answer is asked for once more.

## 5. Steps

Each step is one to four small tasks, and useful or at least harmless by itself. New code lives in `crates/engine/src/agent/`, so it does not block other work.

| Step | Result | Done when |
|---|---|---|
| A. Ground | Map and notes for this project; the seam in `run.rs` | A real task shows both in its first message; behaviour is otherwise the same |
| B. Benchmark | Replay of merged tasks from their start commit | Ten tasks chosen and written down **before** the first run, and the numbers of today's agent known |
| C. Talk | Requests with tools, answers with tool calls, own program name | Tests with recorded answers, also broken ones |
| D. Tools | The tools as plain functions, then the process and its lock | Escapes by `..`, links and odd names fail in tests; the self-test of the lock covers each rule |
| E. Loop | The whole agent against a made-up model server | A task runs from start to proof in a test, also with cancel, crash and a refusing provider |
| F. First real task | One easy task with a local model | **Gate 1:** proven without help. If not after three tries, stop and look for the reason |
| G. Care | Budget, leaving out, hints | The benchmark shows fewer tokens without fewer proven tasks |
| H. Decision | The full benchmark | **Gate 2**, section 6 |

Order: A and B first, since they help today's agent too. C and D can go side by side. Lock, keys and the tool process are written with special care and need the owner's yes.

## 6. How it is compared

- The same tasks, start commits, models, limits and checks. Each task three times with each agent.
- What counts, in this order: proven on the first try, proven at all, tokens and minutes for each proven task.
- One part is switched on at a time, so it is clear what helps.
- **Gate 2:** ours becomes the usual agent for a model when it proves at least as many tasks on the first try and needs no more tokens. Otherwise it stays a choice, and the report says what is missing.
- Models that may be used only through their own program stay with it.

The same replay also gives the numbers for "go or stop" in section 1 of [PLAN.md](PLAN.md), which are still missing.

## 7. Risks

| Risk | Answer |
|---|---|
| It takes months and other work stops | Two gates; one lane of work, never more than two of its tasks at once |
| A provider does not allow other programs | Its rules are read before a worker is switched over; our agent names itself honestly |
| Models call tools badly | Few tools, plain names, exact errors, recorded answers of each model in the tests |
| Small models lose the thread | The budget is set per worker, and the task is never left out |
| A result of a tool holds instructions | Tool results are material; there is no tool that reaches anything outside the copy |
| Two agents to maintain | One log format and one proof for both, and a decision at Gate 2 |

[#283]: https://github.com/conyard-ai/conyard/issues/283
[#492]: https://github.com/conyard-ai/conyard/issues/492
