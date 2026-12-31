# Changelog

What a user of Conyard can notice, in the form of [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Versions will follow [Semantic Versioning](https://semver.org).

There is no release yet. Everything so far is collected under Unreleased and becomes the notes of the first version. Parts that exist in the code but cannot be used yet are left out.

## [Unreleased]

### Added

**Tasks and proof**
- `conyard run` gives one task to an approved model and accepts the result only when Conyard's own checks prove it.
- `conyard init` finds the tests of a project, `enable` asks before its checks may run, and `check` runs them in the lock.
- `conyard check` says which branch it checks. ([#688])
- `conyard setup` lets you choose which models may work, and `doctor` tries the tools, the locks and each model. ([#93])
- A queue with `add`, `work`, `list`, `show`, `apply`, `reject`, `retry` and `cancel`. It survives a crash. ([#81])
- `conyard work --only NAME` runs only the tasks of one worker. ([#209])
- `conyard list --open` leaves out finished tasks. ([#153])
- `conyard show` lists the latest steps of a running task and what to look at closer in a proven one. ([#94], [#144])
- `conyard show` says what a queued task waits for. ([#686])
- A project can name commands that tidy the code before the checks, such as a formatter. ([#148])
- Conyard runs on Linux as well as macOS. ([#83])
- Only a few checks run at the same moment on one computer, and `[work]` in the settings says how many. ([#526])
- A guide for common messages. ([#202])
- `conyard usage` says how many merged tasks needed nobody. ([#525])
- `conyard break ID` breaks the changed lines of a proven task one by one and says which breaks no test noticed. ([#475])
- A guide shows the way of a task from the idea to the merge. ([#783])

**GitHub**
- `conyard add --issue N` takes a task from an issue of your own, with its priority label. Proven tasks become pull requests with their evidence. ([#82])
- An issue whose result was rejected can be added again. ([#697])
- An issue that a person finished counts as done for the tasks behind it. ([#677])
- `conyard review` lets a model read a pull request and comment. It reads large changes in parts and never approves. ([#111], [#115])

**Board**
- `conyard web` shows all tasks and workers live, only on your own computer and after a login. ([#149])
- A page for each task with its contract, attempts, checks, change and full log. ([#174])
- A column for approved pull requests that wait for the merge. ([#185])
- An archive in the menu with every finished task, a search and pages. ([#393])
- A usage page in the menu with the requests and tokens of each worker. ([#322])
- Buttons on the page of a task to try it again or cancel it. ([#263])
- A login lasts 12 hours, also when the board restarts or the browser is closed. ([#176])
- Light and dark theme, and the time a finished task took. ([#137], [#157])
- `conyard board` shows the live board in the terminal. ([#170])
- The board says why no worker has work. ([#702])
- Working workers stand as tiles and all others in one line that opens. ([#657])
- An open page loads itself again after an update. ([#669])
- `conyard board` shows the board in the terminal.
- A worker that rests shows as cooling down on the board. ([#764])
- One page lists all settings with their defaults. ([#784])

### Changed

- Agents see the output of failed checks first. ([#141])
- Agents are asked to search before they read large files. ([#225])
- Pull requests and reviews say only whether a model was local or hosted, not which one. ([#143])
- Files of finished runs are removed after 30 days. A proven result keeps its files until it is merged or closed. ([#92])
- The page of a task shows times in the time zone of the browser. ([#230])
- Busy workers come first on the board. ([#205])
- A worker that is off, ended or over its budget starts no task, and the task says why. ([#326])
- Adding an issue again gives the new contract to a task that needs a person, and the message says whether it was updated. ([#520], [#486])
- An agent is stopped for repeating a step only when the result was the same too. ([#523])
- A worker whose key is refused or whose account is empty is switched off and its task waits. ([#329])

### Fixed

- Programs start reliably on macOS. Before, a task could stop although nothing was wrong. ([#183])
- A local model server that requires a key no longer counts as switched off. ([#207])
- An issue can be added again after its task was cancelled. ([#229])
- Spaces and repeats in the paths of a task no longer cause a rejection. ([#158])
- An issue with several priority labels gets the most urgent one. ([#198])
- Folders left by a stopped check are removed. ([#98])
- A broken pattern in `paths` is refused at once. ([#519])
- `conyard sync` goes on when one pull request cannot be read. ([#518])
- A check ends at its time limit also when it left a program behind. ([#513])
- A check that writes without end is stopped. ([#680])
- A slow model server no longer holds up the queue. ([#294])
- The board needs far less of the processor. ([#700])

### Security

- Agents and checks run in a lock of the system. Other projects, keys and logins stay out of reach, and checks have no network.
- An agent gets only the one login that its model needs. ([#101])
- Forged test results are rejected in Python projects, and agents cannot change the files that guard the checks. ([#71])
- The folder of Conyard, its database and the socket for checks are private to the user. ([#103])
- Paths that lead out of the project are refused. ([#80])
- A result is refused when files of the project changed while the checks ran. ([#543])

[Unreleased]: https://github.com/conyard-ai/conyard/commits/develop
[#71]: https://github.com/conyard-ai/conyard/pull/71
[#80]: https://github.com/conyard-ai/conyard/pull/80
[#81]: https://github.com/conyard-ai/conyard/pull/81
[#82]: https://github.com/conyard-ai/conyard/pull/82
[#83]: https://github.com/conyard-ai/conyard/pull/83
[#92]: https://github.com/conyard-ai/conyard/pull/92
[#93]: https://github.com/conyard-ai/conyard/pull/93
[#94]: https://github.com/conyard-ai/conyard/pull/94
[#98]: https://github.com/conyard-ai/conyard/pull/98
[#101]: https://github.com/conyard-ai/conyard/pull/101
[#103]: https://github.com/conyard-ai/conyard/pull/103
[#111]: https://github.com/conyard-ai/conyard/pull/111
[#115]: https://github.com/conyard-ai/conyard/pull/115
[#137]: https://github.com/conyard-ai/conyard/pull/137
[#141]: https://github.com/conyard-ai/conyard/pull/141
[#143]: https://github.com/conyard-ai/conyard/pull/143
[#144]: https://github.com/conyard-ai/conyard/pull/144
[#148]: https://github.com/conyard-ai/conyard/pull/148
[#149]: https://github.com/conyard-ai/conyard/pull/149
[#153]: https://github.com/conyard-ai/conyard/pull/153
[#157]: https://github.com/conyard-ai/conyard/pull/157
[#158]: https://github.com/conyard-ai/conyard/pull/158
[#170]: https://github.com/conyard-ai/conyard/issues/170
[#174]: https://github.com/conyard-ai/conyard/pull/174
[#176]: https://github.com/conyard-ai/conyard/issues/176
[#183]: https://github.com/conyard-ai/conyard/pull/183
[#185]: https://github.com/conyard-ai/conyard/pull/185
[#198]: https://github.com/conyard-ai/conyard/pull/198
[#202]: https://github.com/conyard-ai/conyard/pull/202
[#205]: https://github.com/conyard-ai/conyard/pull/205
[#207]: https://github.com/conyard-ai/conyard/pull/207
[#209]: https://github.com/conyard-ai/conyard/pull/209
[#225]: https://github.com/conyard-ai/conyard/pull/225
[#229]: https://github.com/conyard-ai/conyard/pull/229
[#230]: https://github.com/conyard-ai/conyard/pull/230
[#263]: https://github.com/conyard-ai/conyard/issues/263
[#294]: https://github.com/conyard-ai/conyard/issues/294
[#322]: https://github.com/conyard-ai/conyard/issues/322
[#326]: https://github.com/conyard-ai/conyard/issues/326
[#329]: https://github.com/conyard-ai/conyard/issues/329
[#393]: https://github.com/conyard-ai/conyard/issues/393
[#475]: https://github.com/conyard-ai/conyard/issues/475
[#486]: https://github.com/conyard-ai/conyard/issues/486
[#513]: https://github.com/conyard-ai/conyard/issues/513
[#518]: https://github.com/conyard-ai/conyard/issues/518
[#519]: https://github.com/conyard-ai/conyard/issues/519
[#520]: https://github.com/conyard-ai/conyard/issues/520
[#523]: https://github.com/conyard-ai/conyard/issues/523
[#525]: https://github.com/conyard-ai/conyard/issues/525
[#526]: https://github.com/conyard-ai/conyard/issues/526
[#543]: https://github.com/conyard-ai/conyard/pull/543
[#657]: https://github.com/conyard-ai/conyard/issues/657
[#669]: https://github.com/conyard-ai/conyard/issues/669
[#677]: https://github.com/conyard-ai/conyard/issues/677
[#680]: https://github.com/conyard-ai/conyard/issues/680
[#686]: https://github.com/conyard-ai/conyard/issues/686
[#688]: https://github.com/conyard-ai/conyard/issues/688
[#697]: https://github.com/conyard-ai/conyard/issues/697
[#700]: https://github.com/conyard-ai/conyard/issues/700
[#702]: https://github.com/conyard-ai/conyard/issues/702
[#764]: https://github.com/conyard-ai/conyard/issues/764
[#783]: https://github.com/conyard-ai/conyard/issues/783
[#784]: https://github.com/conyard-ai/conyard/issues/784
