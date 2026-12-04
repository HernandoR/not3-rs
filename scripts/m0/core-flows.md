# Core flows checklist

Run `node scripts/m0/run-m0.ts`, start Ferrum with the printed command, and work through each flow in a browser. Record the result for every row. Put each gap in `docs/developer/m0-gap-list.md`.

Result values: `pass`, `fail` (add a gap row), `n/a` (say why, for example the provider is not installed).

| Flow                                | What to do                                                                                                   | Result |
| ----------------------------------- | ------------------------------------------------------------------------------------------------------------ | ------ |
| Pair or sign in                     | Enter the printed secret on the pairing screen and reach the main view                                       |        |
| Create a project                    | Add a project from a local folder                                                                            |        |
| Start a thread                      | Create a thread in that project                                                                              |        |
| Run a turn, each available provider | Send a prompt on every provider that is installed and signed in, and see the reply stream                    |        |
| Use a terminal                      | Open a terminal in the thread, run a command, see its output                                                 |        |
| Review a diff                       | Change a file, open the diff view, and read it                                                               |        |
| Run a git action                    | Commit or create a branch from the UI                                                                        |        |
| Change settings                     | Change a setting, reload, and confirm it persists                                                            |        |
| Switch language                     | Switch to another language and confirm the UI text changes                                                   |        |
| Reconnect after a server restart    | Stop and restart Ferrum with the same base directory, and confirm the UI reconnects and the thread is intact |        |
