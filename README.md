# Forge

Pick a project, pick an environment, press start. Forge runs the apps, databases and tunnels in Docker, keeps the keys
sealed, and needs no coding agent to keep things running.

```sh
forge add ~/code/shop                        # finds the apps and what they need
forge env add shop demo                      # no variables: databases and the rest run locally
forge env import shop client-a client-a.env  # or bring your own, any name you like
forge start shop client-a                    # start, or switch to it
forge logs shop api --errors
forge share shop web --public --with api     # a link and its passcode, for an hour
forge stop shop
forge clean shop                             # what can be made again: packages, builds, caches
forge shell shop api                         # a terminal in the api's container, without secrets
```

`forge --help` lists everything. `forge doctor` checks the computer. The Forge window does the same without a terminal.

## Install

- **Windows**: the installer puts the window and the `forge` command in one place, for you only. Forge is never
  installed a second time inside WSL. A project whose files are in WSL runs in the Docker there; a project on a Windows
  drive can use either Docker. Settings, "Where projects run", fixes one for new projects. "Set up Ubuntu" there makes
  `forge` in a WSL terminal the same Forge. An older Forge inside WSL is found, and its projects can be moved over.
- **Mac**: the `.dmg`. **Linux**: the `.deb` or the AppImage. Both need Docker.
- **`forge` in a terminal**: Settings, "Terminal command", says whether it works and where it leads, and adds or removes it.
  The Windows installer and the `.deb` bring it along; removed on Windows, it stays away after an update too. On a Mac it is
  a link in `/usr/local/bin`, for which macOS itself may ask for an administrator's password. For an AppImage it is a copy in
  Forge's own folder with a link in `~/.local/bin`, made new after an update when Forge starts. A `forge` of another program
  is left alone.
- **Android**: the `.apk`. **iPhone**: builds from source; putting it on a phone needs an Apple developer account.
- **A server without a screen**: the `forge` command alone, with `forge serve --pair` for the devices. The first time, and
  whenever a new device is let in, run it at a terminal; after that `forge serve` starts without one, as a service for
  example. Leave the window out there: with it beside the command, Forge asks its questions in it (see "What waits for
  you"). The `.deb` holds both, so take the command out of it:
  `dpkg-deb -x Forge_*.deb forge && sudo install forge/usr/bin/forge /usr/local/bin/forge`, or, where the `.deb` is installed
  already, `sudo install /usr/bin/forge /usr/local/bin/forge`. If the window was open on that computer before, Forge
  remembers it: also end every `forge` there and take `app` out of `settings` in `~/.local/share/forge/state.json`.

Closing the window leaves Forge beside the clock. "Quit" there leaves projects running too.

## Bringing projects in, and making room

- `forge import <folder>` finds one project or many, and `forge import <git address>` clones first. The variables of `.env`
  files become environments: `.env` is `dev`, `.env.staging` is `staging`. Names such as `production` are protected at once.
  There is always a `local` environment too. The window asks before it takes variables over.
- `forge env import shop dev .env` takes a `.env` file into an environment, for every app or one (`--app`). A variable
  that is saved already with another value is asked about first: replace or keep, one by one or all at once (`--replace`,
  `--keep`). Equal values are left as they are. In a protected environment you are asked before a command replaces or
  deletes a value that is saved, also by `forge env set` and `forge env unset`, and commands hear only which names are
  saved there, not which values are the same. `forge env export shop dev .env.dev` writes the values out again, in
  quotes where they need them. The file is readable by you only, inside WSL too; on a drive that can't do that, such as a
  USB stick, Forge says so. Values come out only when you say yes to it in the window or on a paired device, and a protected environment needs its name typed. Agents never get them,
  also not in bypass mode.
- `forge env vault shop` moves the project's own `.env` files into the vault: their values go into the environments, each
  file is kept as it was, sealed, and then it leaves the folder. Files that git tracks are refused: their values are in
  its history anyway. So is a folder with a repository that git can't read. `forge env revert shop` puts them back byte for
  byte, or with `--current` with the values Forge has now; the files as they were are then deleted for good. Both ask you
  first, and for the values of a protected environment you type its name. In the window: an environment's "Files and the
  vault". Forgetting the project deletes the files that are still in the vault, so put them back before that.
- `forge clean` shows what can be made again and how much room it takes. It deletes only folders that git ignores and that
  hold nothing git knows, never while the project runs. Code, `.env` files and local databases stay. A folder with something
  like a key or a database in it isn't chosen by itself, and needs a typed word.
- **Set-up steps** say what a fresh clone needs besides its packages, such as generated code. They run by themselves before a
  start, when what they make is missing or the files they read have changed. So a project starts with one press after a
  clone and after a clean-up. An agent works them out (`set_init`), a person can change them, and `forge recipe` keeps
  them in `forge.toml`:

```toml
[[init]]
name = "Generate the client"
app = "web"
command = "npm run generate"
makes = ["src/generated"]
from = ["schema.json"]
```

## Phones and other computers

On the computer: Devices, turn it on, "Pair a device". On the phone: "Scan the code". On another computer: "Add a
computer" and paste the code. The other device then starts, stops, edits, shares and opens projects of that computer, as you would there: protected environments with the typed name, risky presses with a yes, limits, clean-up, import and bypass mode. It also answers what a command on that computer waits for (see "What waits for you"). Pairing, removing a device, and who may connect, stay at the computer itself, and a shell opens only on its own screen. An
app opens at its usual `localhost` address on the device itself, so pages and their API calls work unchanged.

**Same ports.** What runs on a paired computer is open on a laptop by itself, at the same `localhost` ports, so cookies, CORS
and sign-in addresses work as they do at home. It comes and goes as projects start and stop, also after either computer
restarts, sleeps or changes its network. A port that a program on the laptop uses stays with that program; the app gets
another one and moves back when the port is free. Starting a project on the laptop itself takes its ports back. "Close them
here" closes one project's apps, "Don't sync ports" under Devices all of a computer's. When something is in the way, the page itself says what: the computer is offline,
Tailscale is off, Forge is closed or the project isn't running. If a program on the laptop already uses a port, Forge says so.

- Only paired devices get in. The apps themselves listen on 127.0.0.1 on both sides, so nobody else on the network can open
  them. The one open port says nothing to a device that isn't paired. Docker before version 28 on Linux doesn't keep
  neighbours from such ports; `forge doctor` says so. Sharing an app over Tailscale is different: that link works for
  every device of your Tailscale network, paired or not.
- Devices connect directly, over Tailscale or over a home network that you marked as such, port 41330. Any other address
  is turned away before a word is exchanged. Nothing goes through a server of ours.
- Everything is encrypted (Noise). A code works once, for ten minutes. A device can be removed at any time. That, or
  switching device access off, also ends what it has open, within seconds.
- Android pauses apps in the background, so Forge shows a notification while the browser uses it. "Stop" there ends it.

## Reading code on the phone

"Review code" on a project shows what your agents changed, in the project's folder and in every git worktree of it, newest first:
what isn't committed yet, the whole branch since it left its base, or one commit. Any other file is there too, and a search.
Tap a line to comment on it, then send the review: to a new thread in T3 Code, which gets the folder, the branch and each
comment with its lines, or copied for another agent. When a file changes again after you read it, "Next" stops only at what
is new. The phone keeps no files, only where you were, short marks of the lines you read, and your comments with the lines
they are about. Everything is read on the computer when you look, and it stays as it is: Forge writes nothing into the project. When an agent commits what you are reading, the
review goes on in the commit, with your comments and what you have read. A project without git can be read as well, without changes.

## Ideas

- **Project**: a folder. **App**: something in it that runs. **Environment**: a named set of variables plus where each
  service runs. Forge has no built-in local, staging or production. One environment of a project runs at a time.
- **Services** (Postgres, MySQL, MongoDB, Redis, OpenSearch, AWS, mail) run locally unless the environment's variables,
  AWS account or tunnels point somewhere else. `forge env service` overrides that. Local data is separate for every
  environment and stays when the project stops.
- **forge.toml** (`forge recipe`) describes the apps for teammates. It holds no secrets.

## Safety

- Values are sealed with ChaCha20-Poly1305. The key lives in the system keychain, or in a file only you can read where
  there is no keychain (servers). They reach an app through Docker, so someone who can use Docker on this computer can
  read the values of running apps.
- An app gets its own folder and its own variables, not another app's. `.env` files in the folder are hidden from it.
  Packages are installed in a container without any variables.
- Every project has its own network. Ports open on 127.0.0.1 only.
- Migrations and seeds never run on a remote database when Forge can see them in the start scripts. It can't see
  migrations that an app runs from its own code.
- Protected environments start only when a person types the name, in the window or on a paired device, and are never shared.
- A public link asks every visitor for a six-digit passcode before anything of the app is seen. It is new for each share,
  and after 100 wrong tries the link takes no more. A program sends it in the header `X-Forge-Passcode`. The app itself
  needs no change: pages, uploads, streams and WebSockets pass through as they are.
- An app shared along with it (`--with api`) asks people who open it, but not programs: the page's own calls can't carry a
  passcode to another address. So whoever knows the address of that API can call it until the link ends.
- Public links are refused for environments with remote data, and end on their own.
- Risky buttons, scripts and set-up steps (those that push, undo, delete or deploy) ask a person every time. Agents can't
  run them. A `forge.toml` can't call such a command safe: Forge reads its words itself.
- `forge shell` gives a shell the app's plain values, not its secrets. Those come only with `--secrets` and the environment's
  name typed by you, and so does a shell in a protected environment. One in a project that runs with real services asks too.
- What runs counts, not only what is saved: an environment that was started with real services stays connected to them
  until it is restarted, whatever its settings say since.
- Bypass mode lifts the agent rules above for a time you choose, never the protected environments, remote databases,
  public links or secret values. See Coding agents.
- Known secrets are hidden in logs, and coding agents are given variable names only. That stops accidents, not intent: an
  agent that can change an app's code can make the app print its values.

- Code that is read on a phone comes from the project's folder, its repositories and their worktrees only; links that lead out are not
  followed. Git runs none of the programs that a repository names in its settings, and doesn't go to the network. Files like `.env`, keys
  and credentials are listed, but their content stays on the computer, older versions too. Values Forge has for the
  project are hidden wherever they stand in the code. A secret that Forge doesn't know, in a file with a harmless name, is shown.

### What waits for you

A coding agent with a shell can make a terminal and type into it, so Forge doesn't take a terminal for a person. When a
command needs one, it says "Answer in the Forge window, or on a paired device" and waits there: the window comes to the
front with the question, what it is about and which command asks. It waits five minutes, Ctrl+C takes it back, and anything but
a yes is a no. If Forge isn't running, the command starts it. Where it can't, because there is no screen, as over SSH, only
paired devices can answer, while `forge serve` runs. When nobody can answer, the command says so at once.

- **What asks**: starting, pressing or seeding in a protected environment, risky work, a press or a seed in an environment
  connected to real services, values that come out or go into a shell, `.env` files into the vault and back, replacing or
  deleting a saved value of a protected environment, deleting an environment, going back to a restore point, forgetting a
  project, deleting files that can't be made again, cleaning up all projects at once, bypass mode, and what decides who may
  connect: letting a device in or removing one, which only the window of the computer itself answers. So does saving a button, a set-up step or a seed command as yours, because it then runs with your secrets.
  `--agent` saves it as an agent's, without them and without a question.
- **What doesn't**: anything an agent may do as well, such as saving and deleting values in environments that aren't
  protected. Forge keeps no older value, so protect those whose values you have nowhere else. `--yes` skips only such questions, since an agent can write `--yes`
  too.
- `forge ask`, the window's requests for scripts, follows the same rules, also with `--computer`: a list of requests needs
  nobody, everything else waits for you.
- The answer comes back sealed with the vault key, for that one question, so a program that pretends to be the window
  can't say yes. Bypass mode and the list of paired devices are sealed as well: written into Forge's files by hand they count for nothing.
- **On a server that never had the window** the question stays at the terminal, and there an agent can answer it by
  pretending to be one, or write a device into Forge's files. `forge doctor` says which of the two it is and why.
  Without a terminal, as in a script, what asks is refused there.

This stops an agent that goes through Forge. It doesn't stop a program that goes around it, and one that runs as you can:

- read Forge's key and files, or the values of running apps through Docker,
- change what Forge's files say about a button, an environment or whether the window was ever here, put back an older
  copy of them (bypass mode that you ended early, until its own end), or bring its own copy of Forge along with that (where the
  window was never open, such a copy alone is enough),
- press Yes in the window by controlling the screen or its accessibility tree, or have started Forge itself on a screen of its own,
- change a script on disk after you said yes to the command that runs it. The question shows the scripts of
  `package.json` as they are at that moment.

For agents you don't trust, use another user account or another computer.

## Coding agents

`forge mcp` speaks MCP over standard input. For Claude Code: `claude mcp add forge -- forge mcp`.

- **Buttons.** A project's page has buttons that start a server, a group or everything, or run a command once. The scripts of
  each `package.json` are there from the beginning; those that push, undo, delete or deploy ask first. An agent adds better ones with `set_button` and corrects how an app
  starts with `set_app`; a person can edit or delete each of them. In a terminal: `forge buttons`, `forge button`,
  `forge press`. `forge recipe` writes them to `forge.toml` for teammates.
- **When something doesn't work**, "Let an agent fix it" hands the error to Claude Code, in a terminal, or to a new thread in
  T3 Code, together with what is off limits. The text can also be copied for another agent.
- A command that an agent or a `forge.toml` brought runs without your secrets, and away from anything real the environment is
  connected to. Saving it yourself, in the window, makes it yours. Start commands do get the variables: they
  are the app. `set_app` and `add_project` refuse agents a risky command as part of them, and a `migrate` command that it or a `forge.toml` brought
  runs without your secrets. Commands that migrate or seed only run on local databases, whoever wrote them.
- **One command.** The `run` tool runs a command in an app's container and answers with its output, under the same rules,
  without a button. It refuses risky commands. `heavy: true` says it works the computer hard (a build, a test run).
- Buttons and set-up steps can say `heavy` and `risky` too, in `set_button`, `set_init` and `forge.toml`.
- **Bypass mode.** `forge bypass on --for 2h` (an hour when left out, a day at most), or the window, or a paired device,
  lets agents do for that time what otherwise waits for you: risky commands, buttons and set-up steps, presses in
  environments connected to real services, and their own commands with the environment's variables when they ask to run them (a person
  pressing an agent's button still runs it without secrets). It ends by itself;
  `forge bypass off` ends it sooner. Only a person turns it on: agents can ask whether it is on, and end it. Everything it
  lets through is listed under activity, where it stays for two days or longer. It never lifts the rest: protected environments still need their name typed,
  migrations and seeds stay off remote databases, public links stay closed to real data, and agents still get variable
  names only. A command that has the variables can print them, so turn it on for agents you trust with them.

## Limits

Heavy work gets 2 CPUs and 2g of memory while the computer saves power, or while you are gaming. Everything else runs as it
always does. Each run says when it is limited and why, and `forge status` shows what each part uses now.

```sh
forge limits                                 # the limits, and whether they count now
forge limits --cpus 4 --memory 6g            # for all projects
forge limits shop --memory 4g                # for one; --usual goes back
forge limits --gaming off                    # or --power-saver off
forge start shop local --limited             # limited whatever the power
```

Power saver is read from the system: power profiles on Linux, Low Power Mode on macOS, battery saver on Windows. Gaming comes
from Orbit once you allow it with `forge orbit connect`. Without Orbit, gaming is not known and
nothing is limited for it.

## Development

- `src/` is the engine and the command. `app/window/` is Forge on a computer, all Rust (egui). `app/src-tauri/` and `app/ui/`
  are Forge on a phone (a page in plain JavaScript, no build step). They all ask `src/api.rs`.
- On a computer `forge-app` stays beside the clock and does the work. Its window is a second run of the same program that
  only draws and asks, so a closed window takes no memory.
- `cargo test -p forge-app` presses the window's buttons with a made-up engine. With `FORGE_SHOTS=<folder>` it also draws
  every page there.
- `cargo test` and `node --test tests/gate.mjs tests/code-page.mjs`, then `tests/e2e.sh <part>` for switch, guards, agent, public, keeper, devices, hostile, links, buttons, helper, setup, away and approve
  against the real Docker. `FORGE_WINDOWS=1 FORGE_BIN=/mnt/c/.../forge.exe` runs them with a Windows build from WSL,
  without what a person has to answer. They use a copy of the command without the window beside it, as on a server; `approve` is the one with it.
- Installers: `node app/build.mjs --formats nsis`, or `dmg`, or `deb,appimage`, each on its own system.
  `.github/workflows/build.yml` makes all of them.
- Android: `npx @tauri-apps/cli@2 android build --apk --target aarch64 --split-per-abi` in `app/`, with `FORGE_ANDROID_KEY`
  naming a properties file with `storeFile`, `storePassword`, `keyAlias` and `keyPassword`. An update installs only when it
  is signed with the same key, so keep that key.
- The fonts are Inter and, for code on the phone, JetBrains Mono, under the licence in `app/ui/fonts/OFL.txt`. Code is shown by
  CodeMirror: `npm ci && npm run build` in `app/vendor-src/` makes `app/ui/vendor/codemirror.js` again.

## License

MIT, see `LICENSE`. The fonts in `app/ui/fonts/` have their own license, `OFL.txt`, and CodeMirror in
`app/ui/vendor/` its own (MIT), `LICENSES.txt`.
