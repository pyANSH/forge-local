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
```

`forge --help` lists everything. `forge doctor` checks the computer. The Forge window does the same without a terminal.

## Install

- **Windows**: the installer puts the window and the `forge` command in one place, for you only. Forge is never
  installed a second time inside WSL. A project whose files are in WSL runs in the Docker there; a project on a Windows
  drive can use either Docker. Settings, "Where projects run", fixes one for new projects. "Set up Ubuntu" there makes
  `forge` in a WSL terminal the same Forge. An older Forge inside WSL is found, and its projects can be moved over.
- **Mac**: the `.dmg`. **Linux**: the `.deb` or the AppImage. Both need Docker.
- **Android**: the `.apk`. **iPhone**: builds from source; putting it on a phone needs an Apple developer account.
- **A server without a screen**: the `forge` command alone, with `forge serve --pair` for the devices.

Closing the window leaves Forge beside the clock. "Quit" there leaves projects running too.

## Bringing projects in, and making room

- `forge import <folder>` finds one project or many, and `forge import <git address>` clones first. The variables of `.env`
  files become environments: `.env` is `dev`, `.env.staging` is `staging`. Names such as `production` are protected at once.
  There is always a `local` environment too. The window asks before it takes variables over.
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
computer" and paste the code. The other device then starts, stops, edits, shares and opens projects of that computer. An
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
- Everything is encrypted (Noise). A code works once, for ten minutes. A device can be removed at any time.
- Android pauses apps in the background, so Forge shows a notification while the browser uses it. "Stop" there ends it.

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
- Protected environments start only when a person types the name, in the window or at a terminal, and are never shared.
- A public link asks every visitor for a six-digit passcode before anything of the app is seen. It is new for each share,
  and after 100 wrong tries the link takes no more. A program sends it in the header `X-Forge-Passcode`. The app itself
  needs no change: pages, uploads, streams and WebSockets pass through as they are.
- An app shared along with it (`--with api`) asks people who open it, but not programs: the page's own calls can't carry a
  passcode to another address. So whoever knows the address of that API can call it until the link ends.
- Public links are refused for environments with remote data, and end on their own.
- Known secrets are hidden in logs, and coding agents are given variable names only. That stops accidents, not intent: an
  agent that can change an app's code can make the app print its values.

## Coding agents

`forge mcp` speaks MCP over standard input. For Claude Code: `claude mcp add forge -- forge mcp`.

- **Buttons.** A project's page has buttons that start a server, a group or everything, or run a command once. The scripts of
  each `package.json` are there from the beginning; those that push, undo, delete or deploy ask first. An agent adds better ones with `set_button` and corrects how an app
  starts with `set_app`; a person can edit or delete each of them. In a terminal: `forge buttons`, `forge button`,
  `forge press`. `forge recipe` writes them to `forge.toml` for teammates.
- **When something doesn't work**, "Let an agent fix it" hands the error to Claude Code, in a terminal, or to a new thread in
  T3 Code, together with what is off limits. The text can also be copied for another agent.
- A command that an agent or a `forge.toml` brought runs without your secrets, and away from anything real the environment is
  connected to. Saving it yourself, in the window or at a terminal, makes it yours. Start commands do get the variables: they
  are the app. Commands that migrate or seed only run on local databases, whoever wrote them.

## Development

- `src/` is the engine and the command. `app/window/` is Forge on a computer, all Rust (egui). `app/src-tauri/` and `app/ui/`
  are Forge on a phone (a page in plain JavaScript, no build step). They all ask `src/api.rs`.
- On a computer `forge-app` stays beside the clock and does the work. Its window is a second run of the same program that
  only draws and asks, so a closed window takes no memory.
- `cargo test -p forge-app` presses the window's buttons with a made-up engine. With `FORGE_SHOTS=<folder>` it also draws
  every page there.
- `cargo test` and `node --test tests/gate.mjs`, then `tests/e2e.sh <part>` for switch, guards, agent, public, keeper, devices, hostile, links, buttons, helper, setup and away
  against the real Docker. `FORGE_WINDOWS=1 FORGE_BIN=/mnt/c/.../forge.exe` runs them with a Windows build from WSL.
- Installers: `node app/build.mjs --formats nsis`, or `dmg`, or `deb,appimage`, each on its own system.
  `.github/workflows/build.yml` makes all of them.
- Android: `npx @tauri-apps/cli@2 android build --apk --target aarch64 --split-per-abi` in `app/`, with `FORGE_ANDROID_KEY`
  naming a properties file with `storeFile`, `storePassword`, `keyAlias` and `keyPassword`. An update installs only when it
  is signed with the same key, so keep that key.
- The font is Inter, under the licence in `app/ui/fonts/OFL.txt`.

## License

MIT, see `LICENSE`. The Inter font in `app/ui/fonts/` has its own license, `OFL.txt`.
