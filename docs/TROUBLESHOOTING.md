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
`.conyard/project.toml` (400 by default).

- Split the task into smaller ones and add each with `conyard add task.toml -p 1`.
- Or raise `max_diff_lines` in `.conyard/project.toml` and approve it again
  with `conyard enable`.

## No approved model can work now

No approved worker can take the task: none is approved, or the only local
model does not answer.

- `conyard setup` chooses which models may run.
- `conyard doctor` proves a chosen model answers.
- Then `conyard retry <id>`, or `conyard run task.toml --worker NAME`.
