# How to work well here

- Search for the names in the task first, then read only those functions. Several files have more than 1,000 lines, half of them tests at the end.
- Look for a test that is close to your task, and write yours the same way. Unit tests stand in `mod tests` at the end of the file.
- Tests that open a socket, start a lock, take a file lock or use the key store go into a module called `needs_lock`. The checks here skip it.
- Prefer a pure function that gets time and data as arguments, and test that. Keep reading files and the clock in the thin part around it.
- Warnings are errors. Typical ones: unused code, a needless `clone`, an `if let` that can be joined with `&&`. New public code that nobody calls is fine.
- No new dependency. No fixed address, model, provider or limit in the code.
- Texts for people are short, plain sentences and say what to do next. Pages need no escaping by hand: the templates do it.
- Run the check once your edits are complete. When it fails, fix the first error first.
