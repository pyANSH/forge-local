#!/usr/bin/env bash
# End-to-end checks against the real Docker, in a throwaway FORGE_HOME.
# Usage: tests/e2e.sh [switch] [guards] [agent] [public] [keeper] [devices] [hostile] [links] [buttons] [helper] [setup] [away]   (all of them, side by side, without arguments)
set -uo pipefail
cd "$(dirname "$0")/.."
forge=${FORGE_BIN:-$PWD/target/debug/forge}
if [ $# -ne 1 ]; then
  parts=("${@:-switch}"); [ $# -eq 0 ] && parts=(switch guards agent public keeper devices hostile links buttons helper setup away)
  code=0; pids=()
  for p in "${parts[@]}"; do "$0" "$p" & pids+=($!); done
  for p in "${pids[@]}"; do wait "$p" || code=1; done
  exit $code
fi
part=$1; failed=0
work=$(mktemp -d); homes=$work; name=e2e-${FORGE_WINDOWS:+w-}$part
# FORGE_WINDOWS: FORGE_BIN is the program for Windows, run from WSL. It keeps its files on Windows, as it does for users.
if [ -n "${FORGE_WINDOWS:-}" ]; then
  homes=$(mktemp -d "$(wslpath "$(cd /mnt/c && cmd.exe /c 'echo %TEMP%' 2>/dev/null | tr -d '\r')")/forge-e2e-XXXX")
  export WSLENV=WSL_DISTRO_NAME:FORGE_HOME/p:FORGE_PORT
fi
export FORGE_HOME=$homes/home
cleanup() {
  $forge stop "$name" >/dev/null 2>&1
  docker volume ls -q | grep -E "^fg-(data|save|packages)-$name-|^fg-$name-aws$" | xargs -r docker volume rm >/dev/null 2>&1
  rm -rf "$work"
  # The keeper leaves its folder a few seconds after the project stopped.
  for _ in $(seq 25); do rm -rf "$homes" 2>/dev/null && break; sleep 1; done
  if [ -n "${FORGE_WINDOWS:-}" ]; then
    (cd /mnt/c && cmdkey.exe /list) | tr -d '\r' | grep -oE "LegacyGeneric:target=vault:[^ ]*${homes##*/}[^ ]*" | while read -r key; do (cd /mnt/c && cmdkey.exe "/delete:$key" >/dev/null); done
  fi
}
trap cleanup EXIT
is() { if [[ "$2" == *"$3"* ]]; then echo "ok   $part: $1"; else echo "FAIL $part: $1"; echo "     wanted: $3"; echo "     got: ${2:0:900}"; failed=1; fi; }
not() { if [[ "$2" != *"$3"* ]]; then echo "ok   $part: $1"; else echo "FAIL $part: $1 (found $3)"; failed=1; fi; }
cp -r tests/fixtures/shop "$work/shop"; echo "API_KEY=file-secret-must-stay-hidden" > "$work/shop/api/.env"
case $part in switch) n=1;; guards) n=2;; agent) n=3;; public) n=4;; keeper) n=5;; devices) n=6;; hostile) n=7;; links) n=8;; buttons) n=9;; helper) n=0;; away) n=11;; setup) n=12;; esac
api=$((18080+n)); web=$((13000+n)); [ -z "${FORGE_WINDOWS:-}" ] || { api=$((19080+n)); web=$((14000+n)); }
sed -i "s/18080/$api/" "$work"/shop/api/{server.js,.env.example}; sed -i "s/13000/$web/" "$work/shop/web/server.js"
get() { curl -s -m 10 "http://localhost:$1"; }

if [ "$part" != agent ]; then $forge add "$work/shop" --name "$name" >/dev/null; fi

switch() {
  printf 'TENANT=blue\nAPI_KEY=key-of-blue\n' | $forge env import "$name" blue - --app api >/dev/null
  printf 'TENANT=green\nAPI_KEY=key-of-green\n' | $forge env import "$name" green - --app api >/dev/null
  echo "http://localhost:$api" | $forge env set "$name" blue API_URL --app web >/dev/null
  not "values are sealed on disk" "$(cat "$FORGE_HOME"/*.json)" key-of-blue
  out=$($forge start "$name" blue 2>&1); is "starts" "$out" "api: running  http://localhost:$api"
  is "seed" "$($forge seed "$name" blue --app api --command 'npm run seed' 2>&1)" seeded
  one=$(get $api); is "gets its variables" "$one" '"tenant":"blue"'
  is "local database migrated and seeded" "$one" '"items":2'
  is "local redis" "$one" '"visits":1'
  not ".env in the folder is hidden" "$one" must-stay-hidden
  not "web gets no key of the api" "$(get $web)" API_KEY
  not "keys are not in docker's command line" "$(docker inspect -f '{{.Config.Cmd}} {{.Path}} {{.Args}}' "fg-$name.app.api")" key-of-blue
  logs=$($forge logs "$name" api); is "logs hide keys" "$logs" "[API_KEY]"; not "logs have no key" "$logs" key-of-blue
  ip=$(docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' "fg-$name")
  reach() { docker run --rm "$@" --entrypoint nc alpine/socat -z -w 3 "$ip" 5432 >/dev/null 2>&1 && echo reached || echo blocked; }
  is "the check itself can reach the database" "$(reach --network "fg-$name")" reached
  is "other projects can't reach the database" "$(reach)" blocked
  is "one-off commands get the AWS settings" "$(docker exec "fg-$name" ls /aws; $forge seed "$name" blue --app api --command 'cat /aws/config' 2>&1)" "[default]"
  $forge save "$name" blue before >/dev/null; is "restore point" "$?" 0
  $forge save "$name" blue before-2 >/dev/null;
  # A Windows program doesn't see this made-up terminal as one.
  [ -n "${FORGE_WINDOWS:-}" ] || is "restores after a typed name" "$(script -qec "$forge restore $name blue before" /dev/null <<<blue)" "restored 2"
  not "a restore point takes only its own data" "$(docker volume ls -q | grep "^fg-data-$name")" "2-postgres"
  t=$(date +%s%N); out=$($forge start "$name" green 2>&1); is "switches" "$out" "api: running"
  echo "note $part: switch took $((($(date +%s%N)-t)/1000000)) ms"
  two=$(get $api); is "new variables" "$two" '"tenant":"green"'; is "own empty database" "$two" '"items":0'
  $forge start "$name" blue >/dev/null 2>&1; is "data survives a switch" "$(get $api)" '"items":2'
  curl -s -m 5 "http://localhost:$api/crash" >/dev/null
  sleep 1; is "a crash is explained" "$($forge status "$name" 2>&1)" "crashed on purpose"
  $forge stop "$name" >/dev/null; is "nothing left after stop" "[$(docker ps -aq --filter "label=forge.project=$name")]" "[]"
}

guards() {
  sed -i 's/"dev":"node server.js",//' "$work/shop/api/package.json"; $forge add "$work/shop" --name "$name" >/dev/null
  echo 'postgres://u:p4ssword@db.example.com/x' | $forge env import "$name" real - >/dev/null 2>&1
  $forge env add "$name" live --protected >/dev/null
  echo 'DATABASE_URL=postgres://u:p4ssword@db.example.com/x' | $forge env import "$name" real - --app api >/dev/null
  is "never migrates a remote database" "$($forge start "$name" real 2>&1)" "Nothing was started"
  is "nothing was started" "[$(docker ps -aq --filter "label=forge.project=$name")]" "[]"
  is "protected needs a person" "$(echo live | $forge start "$name" live 2>&1)" "needs a person"
  is "seed needs a running local environment" "$($forge seed "$name" real --app api --command 'npm run seed' 2>&1)" "isn't running"
  is "show says remote" "$($forge env show "$name" real)" "postgres: remote"
  is "docker settings are refused" "$(echo 'DOCKER_HOST=tcp://x' | $forge env import "$name" real - 2>&1)" "skipped DOCKER_HOST"
  is "compare" "$($forge env compare "$name" real live)" "DATABASE_URL"
  is "public link refused for remote data" "$($forge start "$name" real --only web >/dev/null 2>&1; $forge share "$name" web --public 2>&1)" "connected to real systems"
  mkdir "$work/evil"; printf '[apps.x]\ndir = "../shop"\nimage = "node:24"\nrun = "id"\nport = 1\n' > "$work/evil/forge.toml"
  is "a recipe can't leave its folder" "$($forge add "$work/evil" 2>&1)" "outside the project"
  $forge stop "$name" >/dev/null
  python3 -I -c "import socket,time;s=socket.socket();s.setsockopt(1,2,1);s.bind(('127.0.0.1',$web));s.listen();time.sleep(12)" & sleep 0.5
  is "a taken port is moved and said" "$($forge start "$name" real --only web 2>&1)" "port $web is taken"
}

agent() {
  ask() { printf '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"%s","arguments":%s}}\n' "$1" "$2" | $forge mcp; }
  is "lists tools" "$(echo '{"jsonrpc":"2.0","id":1,"method":"tools/list"}' | $forge mcp)" add_environment
  $forge add "$work/shop" --name "$name" >/dev/null
  ask add_environment "{\"project\":\"$name\",\"environment\":\"demo\"}" >/dev/null
  echo key-for-agents | $forge env set "$name" demo API_KEY --app api >/dev/null
  $forge env add "$name" live --protected >/dev/null
  not "sees no values" "$(ask projects '{}')" key-for-agents
  is "sees names" "$(ask projects '{}')" API_KEY
  is "starts" "$(ask start "{\"project\":\"$name\",\"environment\":\"demo\"}")" "http://localhost:$api"
  is "can't start protected" "$(ask start "{\"project\":\"$name\",\"environment\":\"live\"}")" "A person has to start it"
  is "fills the database" "$(ask seed "{\"project\":\"$name\",\"app\":\"api\",\"command\":\"npm run seed\"}")" seeded
  is "the app outlives the agent" "$(get $api)" '"items":2'
  not "log without keys" "$(ask logs "{\"project\":\"$name\",\"part\":\"api\",\"all\":true}")" key-for-agents
}

public() {
  $forge env add "$name" demo >/dev/null
  echo "http://localhost:$api" | $forge env set "$name" demo API_URL --app web >/dev/null
  $forge start "$name" demo >/dev/null 2>&1
  out=$($forge share "$name" web --public --with api --minutes 3 2>&1); is "links" "$out" trycloudflare.com
  code=$(grep -oE 'Passcode: [0-9]{6}$' <<<"$out" | cut -d' ' -f2); is "a passcode" "[${#code}]" "[6]"
  # Asking for a new name too early makes resolvers remember that it doesn't exist. All these names have one address.
  edge=$(curl -s -m 10 "https://dns.google/resolve?name=api.trycloudflare.com&type=A" | grep -oE '"data":"[0-9.]+' | head -1 | cut -d'"' -f4)
  open() { link=$(grep -oE "^$1: https://[^ ]+" <<<"$out" | tr -d '\r' | cut -d' ' -f2); host=${link#https://}; shift; curl -sS -m 10 --resolve "$host:443:$edge" "$@" "$link" 2>&1; }
  for _ in 1 2 3 4 5 6; do page=$(open web -H 'Accept: text/html'); [[ $page == *passcode* ]] && break; sleep 3; done
  is "asks for the passcode" "$page" "Enter the passcode"; not "shows nothing of the app" "$page" localhost
  is "a wrong one opens nothing" "$(open web -H 'Accept: text/html' -d forge-passcode=12345)" "six digits"
  page=$(open web -c "$work/jar" -b "$work/jar" -L --post303 -d "forge-passcode=$code"; open web -b "$work/jar")
  is "the right one opens the page" "$page" "\"host\":\"localhost:$web\""
  is "calls the shared api" "$page" '"api":"https://'
  is "the page's calls reach the api" "$(open api)" '"items"'
  is "a person is asked at the api too" "$(open api -H 'Accept: text/html')" "Enter the passcode"
  is "status shows link and passcode" "$($forge status "$name")" "(public, passcode $code"
  not "the passcode is on no command line" "$(docker inspect -f '{{.Path}} {{.Args}} {{.Config.Labels}}' "fg-$name.gate.web" "fg-$name.share.web"; docker logs "fg-$name.gate.web" 2>&1)" "$code"
  for _ in $(seq 100); do left=$(docker ps -aq --filter "label=forge.project=$name" --filter label=forge.role=share); [ -z "$left" ] && break; sleep 2; done
  is "closes on its own" "[$left]" "[]"; is "app still runs" "$(get $web)" host
}

keeper() {
  # Windows processes are asked for on Windows.
  if [ -n "${FORGE_WINDOWS:-}" ]; then keepers() { powershell.exe -NoProfile -Command "(Get-CimInstance Win32_Process -Filter \"name='forge.exe' and CommandLine like '%keep $name%'\" | Measure-Object).Count" | tr -d '\r'; }
  else keepers() { pgrep -fc "forge keep $name"; }; fi
  $forge env add "$name" demo >/dev/null; $forge start "$name" demo >/dev/null 2>&1
  is "one keeper" "$(keepers)" 1
  $forge start "$name" demo >/dev/null 2>&1; sleep 22; is "still one after another start" "$(keepers)" 1
  $forge stop "$name" >/dev/null; for _ in $(seq 20); do [ "$(keepers)" = 0 ] && break; sleep 1; done
  is "the keeper ends with the project" "$(keepers)" 0
}

devices() {
  export FORGE_PORT=$((41390 + n + ${FORGE_WINDOWS:-0} * 10)); phone() { FORGE_HOME=$homes/phone $forge ask "$@" 2>&1; }
  $forge env add "$name" demo >/dev/null; printf 'API_KEY=realapikey123\n' | $forge env import "$name" demo - --app api >/dev/null
  $forge serve --pair >"$work/code" 2>"$work/serve.log" </dev/null & server=$!
  for _ in $(seq 40); do grep -q forge: "$work/code" && break; sleep 0.3; done
  code=$(tr -d '\r' <"$work/code"); near=$(sed -E 's#^(forge:[^/]+/[^/]+/[^/]+)/[^/]+/#\1/127.0.0.1/#' <<<"$code"); key=${near#forge:}; key=${key%%/*}
  wrong=$(sed -E 's#^(forge:[^/]+)/.{8}#\1/00000000#' <<<"$near")
  is "a wrong code is refused" "$(phone pair "{\"code\":\"$wrong\",\"name\":\"Phone\"}")" "doesn't work any more"
  is "pairs" "$(phone pair "{\"code\":\"$near\",\"name\":\"Phone\"}")" "$key"
  FORGE_HOME=$homes/stranger $forge ask pair "{\"code\":\"$near\"}" >"$work/second" 2>&1; not "a code works once" "$(cat "$work/second")" "\"$key\""
  is "sees the projects" "$(phone overview --computer "$key")" "\"project\":\"$name\""
  is "starts a project" "$(phone start "{\"project\":\"$name\",\"env\":\"demo\"}" --computer "$key")" '"state":"running"'
  out=$(phone project "{\"project\":\"$name\"}" --computer "$key"); is "sees names" "$out" API_KEY; not "never values" "$out" realapikey123
  not "logs without keys" "$(phone logs "{\"project\":\"$name\",\"part\":\"api\"}" --computer "$key")" realapikey123
  is "can't let others in" "$(phone offer '{}' --computer "$key")" "doesn't know"
  FORGE_HOME=$homes/phone $forge ask open "{\"project\":\"$name\",\"app\":\"web\"}" --computer "$key" --hold >"$work/open" 2>&1 & holder=$!
  for _ in $(seq 40); do grep -q address "$work/open" && break; sleep 0.3; done
  is "a stranger with the code alone can't connect again" "$(FORGE_HOME=$homes/stranger $forge ask overview --computer "$key" 2>&1)" "isn't paired"
  is "the app opens on the phone's own localhost" "$(curl -s -m 10 "$(grep -oE 'http://localhost:[0-9]+' "$work/open")")" host
  is "no other port of the computer" "$(phone forward "{\"project\":\"$name\",\"port\":22}" --computer "$key")" "isn't open"
  $forge ask remove_device "{\"key\":\"$($forge ask devices | grep -oE '"key":"[0-9a-f]{64}"' | head -1 | cut -d'"' -f4)\"}" >/dev/null
  is "a removed device is out" "$(phone overview --computer "$key")" "refused this device"
  [ -z "${FORGE_WINDOWS:-}" ] || powershell.exe -NoProfile -Command "Get-CimInstance Win32_Process -Filter \"name='forge.exe' and (CommandLine like '%serve --pair%' or CommandLine like '%$name%hold%')\" | % { Stop-Process -Force \$_.ProcessId }"
  kill $holder $server; wait $holder $server 2>/dev/null
}
hostile() {
  mkdir "$work/outside" "$work/shop/api/config"; echo outside-text > "$work/outside/secret.txt"
  echo 'HIDDEN=must-stay-hidden' | tee "$work/shop/api/config/.env" "$work/shop/api/client-a.env" >/dev/null
  $forge env add "$name" demo >/dev/null
  printf 'API_KEY=realapikey123\nDIRECT_URL=postgres://u:p@direct.example.invalid/x\n' | $forge env import "$name" demo - --app api >/dev/null
  is "a remote address under any name counts" "$($forge env show "$name" demo)" "postgres: remote"
  sed -i 's/"dev":"node server.js"/"dev":"npm run setup \&\& node server.js","setup":"npm run migrate"/' "$work/shop/api/package.json"
  is "scripts are judged again at every start" "$($forge start "$name" demo 2>&1)" "Nothing was started"
  $forge env service "$name" demo postgres local >/dev/null
  is "made local, it starts" "$($forge start "$name" demo 2>&1)" "api: running"
  run() { printf '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"seed","arguments":{"project":"%s","app":"api","command":"%s"}}}\n' "$name" "$1" | $forge mcp; }
  out=$(run 'echo [$API_KEY] $DIRECT_URL; cat config/.env client-a.env; echo end')
  not "every .env file is hidden" "$out" must-stay-hidden; is "an agent's seed runs without the keys" "$out" "[] postgresql://forge"
  is "every address leads to the local database" "$out" "@localhost:5432/app"
  $forge env add "$name" safe --protected >/dev/null
  is "an agent can't confirm for a person" "$($forge ask start "{\"project\":\"$name\",\"env\":\"safe\",\"confirm\":\"safe\"}" 2>&1 </dev/null)" "needs a person"
  $forge env protect "$name" demo >/dev/null; is "an agent runs nothing in a protected environment" "$(run id)" "protected"
  $forge stop "$name" >/dev/null; mv "$work/shop/web" "$work/web"; ln -s "$work/outside" "$work/shop/web"; $forge env add "$name" other >/dev/null
  is "a folder that became a link is refused" "$($forge start "$name" other 2>&1)" "leads outside the project"
}

buttons() {
  ask() { printf '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"%s","arguments":%s}}\n' "$1" "$2" | $forge mcp; }
  running() { docker ps --filter "label=forge.project=$name" --filter label=forge.role=app --format '{{.Label "forge.part"}}' | sort | xargs; }
  echo 'console.log("built with [" + process.env.API_KEY + "] " + process.env.TENANT)' > "$work/shop/api/build.js"
  sed -i 's/"dev":/"build":"node build.js","fail":"node nothing-here.js","forever":"sleep 600","start:other":"node server.js","dev":/' "$work/shop/api/package.json"
  printf 'TENANT=blue\nAPI_KEY=key-of-blue\n' | $forge env import "$name" demo - --app api >/dev/null
  is "scripts are found" "$(ask scripts "{\"project\":\"$name\"}")" 'start:other'
  is "an agent makes a button for one server" "$(ask set_button "{\"project\":\"$name\",\"name\":\"Just web\",\"about\":\"Only the site\",\"start\":[\"web\"]}")" "saved"
  is "and for a group" "$(ask set_button "{\"project\":\"$name\",\"name\":\"API, other way\",\"start\":[\"api\"],\"commands\":{\"api\":\"npm run start:other\"}}")" "saved"
  is "and for a build" "$(ask set_button "{\"project\":\"$name\",\"name\":\"Build\",\"app\":\"api\",\"command\":\"npm run build\"}")" "saved"
  is "not for apps that don't exist" "$(ask set_button "{\"project\":\"$name\",\"name\":\"X\",\"start\":[\"nope\"]}")" 'there is no app'
  is "a build needs nothing running, and no keys when an agent wrote it" "$(ask press "{\"project\":\"$name\",\"name\":\"Build\",\"environment\":\"demo\"}")" "built with [undefined] blue"
  is "one press starts one server" "$($forge ask press "{\"project\":\"$name\",\"env\":\"demo\",\"name\":\"Just web\"}" 2>&1)" '"app":"web"'
  is "only that one" "[$(running)]" "[web]"
  is "the project isn't called broken for it" "$($forge ask overview)" '"all":1'
  $forge ask press "{\"project\":\"$name\",\"env\":\"demo\",\"name\":\"API, other way\"}" > "$work/group" 2>&1
  is "a group joins what runs" "[$(running)] $(cat "$work/group")" "[api web]"
  is "with its own command" "$(docker inspect -f '{{.Config.Cmd}}' "fg-$name.app.api")" "start:other"
  $forge restart "$name" >/dev/null 2>&1; is "a restart keeps that" "$(docker inspect -f '{{.Config.Cmd}}' "fg-$name.app.api") [$(running)]" "start:other] [api web]"
  is "it answers" "$(get $api)" '"tenant":"blue"'
  # A Windows program doesn't see this made-up terminal as one, and takes the asker for an agent.
  [ -n "${FORGE_WINDOWS:-}" ] || is "a script runs with one press" "$(script -qec "$forge ask press '{\"project\":\"$name\",\"env\":\"demo\",\"app\":\"api\",\"script\":\"build\"}'" /dev/null)" "built with [[API_KEY]] blue"
  is "a script that seeds reaches the local database" "$($forge ask press "{\"project\":\"$name\",\"env\":\"demo\",\"app\":\"api\",\"script\":\"seed\"}" 2>&1)" "seeded"
  is "a failure says why" "$($forge ask press "{\"project\":\"$name\",\"env\":\"demo\",\"app\":\"api\",\"script\":\"fail\"}" 2>&1)" "A package is missing"
  $forge ask press "{\"project\":\"$name\",\"env\":\"demo\",\"app\":\"api\",\"script\":\"forever\"}" > "$work/forever" 2>&1 & waiting=$!
  for _ in $(seq 40); do docker ps --format '{{.Names}}' | grep -qx "fg-$name.task.api" && break; sleep 0.5; done
  $forge ask press_stop "{\"project\":\"$name\"}" >/dev/null; wait $waiting; is "what never ends can be stopped" "$(cat "$work/forever")" "Stopped before it was done"
  is "the servers still run" "[$(running)]" "[api web]"
  $forge env add "$name" live --protected >/dev/null
  is "no agent presses in a protected environment" "$(ask press "{\"project\":\"$name\",\"name\":\"Build\",\"environment\":\"live\"}")" "a person has to"
  is "nor starts there" "$(ask press "{\"project\":\"$name\",\"name\":\"Just web\",\"environment\":\"live\"}")" "A person has to start it"
  printf 'DIRECT_URL=postgres://u:p@db.example.invalid/x\n' | $forge env import "$name" far - --app api >/dev/null
  is "a script that seeds never reaches a remote database" "$($forge ask press "{\"project\":\"$name\",\"env\":\"far\",\"app\":\"api\",\"script\":\"seed\"}" 2>&1)" "only run on local ones"
  is "nor a start button that migrates" "$(ask set_button "{\"project\":\"$name\",\"name\":\"Migrates\",\"start\":[\"api\"],\"commands\":{\"api\":\"npm start\"}}"; ask press "{\"project\":\"$name\",\"name\":\"Migrates\",\"environment\":\"far\"}")" "Nothing was started"
  is "an agent corrects how an app starts" "$(ask set_app "{\"project\":\"$name\",\"app\":\"api\",\"run\":\"npm run start:other\"}"; ask scripts "{\"project\":\"$name\"}")" 'start_command\":\"npm run start:other'
  $forge recipe "$name" >/dev/null; is "teammates get the buttons" "$(cat "$work/shop/forge.toml")" '[buttons."Just web"]'
  $forge add "$work/shop" --name "$name" >/dev/null; is "looking again keeps the buttons" "$($forge buttons "$name")" "Just web: starts web"
  is "an agent removes its button" "$(ask remove_button "{\"project\":\"$name\",\"name\":\"Build\"}")" removed
}

helper() {
  # A made-up Claude Code, T3 Code and terminal, first on the path of a login shell.
  [ -z "${FORGE_WINDOWS:-}" ] || { echo "skip $part: it would open windows"; return; }
  $forge env add "$name" demo >/dev/null; echo secret-of-mine-1 | $forge env set "$name" demo API_KEY >/dev/null
  mkdir -p "$work/bin" "$work/me/.t3/userdata"; export HOME=$work/me SHELL=/bin/bash TERMINAL=$work/bin/term T3CODE_HOME=$work/me/.t3 OUT=$work/out
  mkdir "$OUT"; echo "PATH=$work/bin:/usr/bin:/bin" | tee "$HOME/.bash_profile" > "$HOME/.bashrc"
  printf '#!/bin/sh\nshift\nexec "$@" > "$OUT/terminal" 2>&1\n' > "$work/bin/term"
  printf '#!/bin/sh\n{ pwd; for a; do echo "<$a>"; done; } > "$OUT/claude"\n' > "$work/bin/claude"
  printf '#!/bin/sh\necho "$PWD $*" >> "$OUT/t3"\n[ "$1 $2" != "thread start" ] || { [ -e "$OUT/known" ] || exit 1; cat > "$OUT/message"; }\n[ "$1 $2" != "project add" ] || touch "$OUT/known"\n' > "$work/bin/t3"
  chmod +x "$work"/bin/*
  is "finds the agents" "$($forge ask agents "{\"project\":\"$name\"}" 2>&1)" '["claude","t3"]'
  $forge ask agent "{\"project\":\"$name\",\"with\":\"claude\",\"env\":\"demo\",\"error\":\"it said secret-of-mine-1 \$(touch $work/oops)\",\"note\":\"quick please\"}" >/dev/null 2>&1
  for _ in $(seq 20); do [ -s "$OUT/claude" ] && break; sleep 0.3; done
  is "Claude Code opens in the project" "$(head -1 "$OUT/claude")" "$work/shop"
  is "with Forge's tools" "$(cat "$OUT/claude")" '"args":["mcp"]'
  job=$(printf '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"task","arguments":{"project":"%s"}}}\n' "$name" | $forge mcp)
  is "it can read the job" "$job" "quick please"; is "with the error, without the key" "$job" "it said [API_KEY]"; not "no key at all" "$job" secret-of-mine
  is "T3 Code takes it" "$($forge ask agent "{\"project\":\"$name\",\"with\":\"t3\",\"env\":\"demo\"}" 2>&1)" "A new thread"
  is "in the project, added when it is new" "$(cat "$OUT/t3")" "$work/shop project add ."
  is "about the buttons" "$(cat "$OUT/message")" "Set up the project"
  not "an error is never run" "$(ls "$work")" oops
  is "or the text to copy" "$($forge ask agent "{\"project\":\"$name\",\"with\":\"copy\"}")" "Set up the project"
}

links() {
  $forge env add "$name" demo >/dev/null; $forge start "$name" demo >/dev/null 2>&1
  is "a wrong name opens nothing" "$($forge share "$name" wbe --public --with api 2>&1)" "wbe isn't running"
  is "no link is left" "[$(docker ps -aq --filter "label=forge.project=$name" --filter label=forge.role=share)]" "[]"
  $forge stop "$name" >/dev/null
  echo 'DATABASE_URL=postgres://u:p4ssword@db.example.com/x' | $forge env import "$name" demo - --app api >/dev/null
  $forge start "$name" demo >/dev/null 2>&1
  $forge env service "$name" demo postgres local >/dev/null
  is "what runs now counts, not only what is saved" "$($forge share "$name" web --public 2>&1)" "since its last start"
}
# A container is the laptop: another computer, with its own ports and a network that can be cut.
setup() {
  ask() { printf '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"%s","arguments":%s}}\n' "$1" "$2" | $forge mcp; }
  made() { cat "$work/shop/api/gen/runs" 2>/dev/null | wc -l; }
  cd "$work/shop"; printf 'node_modules\ngen\ndist\n.env\n' > .gitignore; git init -q; git add -A >/dev/null 2>&1; cd - >/dev/null
  # Counts its runs outside of what is cleaned up.
  echo 'const fs=require("fs");fs.mkdirSync("gen",{recursive:true});fs.appendFileSync("runs","x\n");fs.copyFileSync("runs","gen/runs");fs.writeFileSync("gen/big","x".repeat(2e6));fs.writeFileSync("gen/key","["+(process.env.API_KEY||"")+"]")' > "$work/shop/api/gen.js"
  printf 'TENANT=blue\nAPI_KEY=key-of-blue\n' | $forge env import "$name" demo - --app api >/dev/null
  steps="{\"project\":\"$name\",\"steps\":[{\"name\":\"Make the client\",\"app\":\"api\",\"command\":\"node gen.js\",\"makes\":[\"gen\"],\"from\":[\"package.json\"]}]}"
  is "a step can't leave its app" "$(ask set_init "${steps/\[\\\"gen\\\"\]/[\\\"../x\\\"]}" ; ask set_init "$(sed 's/"makes":\["gen"\]/"makes":["..\/x"]/' <<<"$steps")")" "inside the app"
  is "an agent says what a fresh clone needs" "$(ask set_init "$steps")" saved
  is "it runs before the start" "$($forge start "$name" demo 2>&1)" "set-up: Make the client"; is "once" "$(made)" 1
  is "without the user's keys" "$(cat "$work/shop/api/gen/key")" "[]"
  $forge restart "$name" >/dev/null 2>&1; is "not again when nothing changed" "$(made)" 1
  rm -r "$work/shop/api/gen"; $forge restart "$name" >/dev/null 2>&1; is "again when what it makes is gone" "$(made)" 2
  echo >> "$work/shop/api/package.json"; $forge restart "$name" >/dev/null 2>&1; is "again when what it reads changed" "$(made)" 3
  $forge seed "$name" demo --app api --command 'npm run seed' >/dev/null 2>&1
  mkdir -p "$work/shop/web/node_modules/a" "$work/shop/web/dist" "$work/shop/web/uploads"; for f in node_modules/a/b dist/b uploads/b; do head -c 3000000 /dev/zero > "$work/shop/web/$f"; done
  is "nothing goes while it runs" "$($forge clean "$name" --yes 2>&1)" "is running. Stop it first"
  $forge stop "$name" >/dev/null; out=$($forge clean "$name" --yes 2>&1)
  is "cleans up packages, builds and what steps make" "$out" "freed"; is "the packages in Docker too" "$out" "packages of api"
  is "code, uploads and .env stay" "$(cd "$work/shop"; ls -d api/.env api/server.js web/uploads/b web/server.js web/dist web/node_modules api/gen 2>/dev/null | xargs)" "api/.env api/server.js web/server.js web/uploads/b"
  docker volume create "fg-packages-$name-stranger-web" >/dev/null
  not "packages of another Forge aren't offered" "$($forge ask clean_look '{}' 2>&1)" "stranger"
  is "nothing is left to clean" "$($forge clean "$name" --yes 2>&1)" "nothing to clean up"
  out=$($forge start "$name" demo 2>&1); is "the next start puts it all back" "$out" "api: running"; is "with its steps" "$out" "set-up: Make the client"
  is "and the data is still there" "$(get $api)" '"items":2'
  is "a person's typed name is needed for all projects" "$($forge clean --yes </dev/null 2>&1)" "only a person"
  $forge step "$name" "Always fails" --app web --command 'echo no-such-thing; exit 3' </dev/null >/dev/null; $forge stop "$name" >/dev/null
  out=$($forge start "$name" demo 2>&1); is "a step that fails is named" "$out" 'the set-up step "Always fails" failed'; is "with its output" "$out" no-such-thing
  $forge step "$name" "Always fails" --remove </dev/null >/dev/null
  $forge recipe "$name" >/dev/null; is "teammates get the steps" "$(cat "$work/shop/forge.toml")" "[[init]]"
  # A folder with many projects, one of them a fresh clone of this one.
  mkdir "$work/code"; cp -r "$work/shop" "$work/code/$name-two"; rm -r "$work/code/$name-two/api/gen"; mkdir "$work/code/$name-site"
  echo '{"scripts":{"dev":"node x.js"}}' > "$work/code/$name-site/package.json"; echo 'A=one' > "$work/code/$name-site/.env"; echo 'A=two' > "$work/code/$name-site/.env.local"; echo 'A=real' > "$work/code/$name-site/.env.production"; echo 'A=' > "$work/code/$name-site/.env.example"
  out=$($forge import "$work/code" 2>&1); is "finds the projects in a folder" "$out" "2 projects are in there"; is "and their variables" "$out" ".env, .env.local, .env.production"
  out=$($forge import "$work/code/$name-site" 2>&1); is "makes environments of .env files" "$out" "dev from .env.local"; is "a real one is protected" "$($forge list)" "dev, local, production (protected)"
  is "takes the steps along" "$($forge import "$work/code/$name-two" --no-variables >/dev/null 2>&1; $forge ask project "{\"project\":\"$name-two\"}")" '"due":true'
  out=$($forge import https://github.com/pyANSH/forge-local --into "$work/clones" 2>&1); is "clones a git address" "$out" "cloning forge-local"; is "into the chosen folder" "$(ls "$work/clones/forge-local")" Cargo.toml
  is "a strange address is refused" "$($forge import "ext::sh -c id" 2>&1)" "no folder"
}

away() {
  [ -n "${FORGE_WINDOWS:-}" ] && { echo "note away: left out, its laptop is a Linux container"; return; }
  export FORGE_PORT=41389; box=e2e-laptop; docker rm -f $box >/dev/null 2>&1; docker network create $box >/dev/null 2>&1
  $forge env add "$name" demo >/dev/null; $forge start "$name" demo >/dev/null 2>&1
  serve() { $forge serve "$@" >"$work/code" 2>"$work/serve.log" </dev/null & server=$!; }
  serve --home --pair; for _ in $(seq 40); do grep -q forge: "$work/code" && break; sleep 0.3; done
  docker run -d --init --name $box -v "$forge:/usr/local/bin/forge:ro" -e FORGE_HOME=/tmp/forge node:24 sleep 3000 >/dev/null
  box() { docker exec $box "$@" 2>&1; }
  # Both networks of the container lead to this computer.
  way() { docker network inspect -f '{{(index .IPAM.Config 0).Gateway}}' "$1"; }
  code=$(sed -E "s#^(forge:[^/]+/[^/]+/[^/]+)/[^/]+/#\1/$(way bridge),$(way $box)/#" "$work/code"); key=${code#forge:}; key=${key%%/*}
  laptop() { box forge ask "$1" "$2" --computer "$key"; }
  page() { box curl -s -m 30 -H 'Accept: text/html' "localhost:${1:-$web}"; }
  is "pairs" "$(box forge ask pair "{\"code\":\"$code\",\"name\":\"Laptop\"}")" "$key"
  is "one press opens a project" "$(laptop open "{\"project\":\"$name\",\"app\":\"web\"}")" "\"address\":\"http://localhost:$web\",\"notes\":[]"
  docker exec -d $box forge serve; sleep 2
  is "the page, at its usual address" "$(page)" '"host"'; is "its api too" "$(page $api)" '"items"'
  is "also over IPv6" "$(box curl -s -g -m 20 "http://[::1]:$web")" '"host"'
  t=$(date +%s%N); is "many at once" "$(box sh -c "seq 60 | xargs -P 12 -I{} curl -s -m 30 -o /dev/null -w '%{http_code}\n' localhost:$web" | sort | uniq -c)" "60 200"; echo "note $part: 60 connections took $((($(date +%s%N)-t)/1000000)) ms"
  docker restart -t 1 $box >/dev/null; docker exec -d $box forge serve; sleep 2
  is "still there after the laptop restarted" "$(page)" '"host"'
  docker network disconnect bridge $box; is "without a network it says so" "$(page)" "can't be reached"
  docker network connect $box $box; is "back on another network" "$(page)" '"host"'
  # Asleep with a connection open: nothing says goodbye.
  held() { ss -Htn state established "( sport = :$FORGE_PORT )" | wc -l; }
  docker exec -d $box node -e "require('net').connect($web,'127.0.0.1').write('GET / HTTP/1.1\r\nHost: x\r\n')"; sleep 1.5; before=$(held)
  docker network disconnect $box $box; for _ in $(seq 40); do [ "$(held)" = 0 ] && break; sleep 2; done
  is "a sleeping laptop's connections are let go" "$([ "$before" -gt 0 ] && echo some) to $(held)" "some to 0"
  docker network connect bridge $box
  kill $server; wait $server 2>/dev/null; is "Forge is off at home" "$(page)" "can't be reached"
  serve; sleep 1; is "Forge is on again at home" "$(page)" '"host"'
  $forge stop "$name" >/dev/null; is "a stopped project is named" "$(page)" "$name isn't running"
  python3 -I -c "import socket,time;s=socket.socket();s.setsockopt(1,2,1);s.bind(('127.0.0.1',$web));s.listen();time.sleep(60)" & taken=$!; sleep 0.5
  is "starts from the laptop" "$(laptop start "{\"project\":\"$name\",\"env\":\"demo\"}")" "port $web is taken"
  is "under another number at home, the same here" "$(page)" '"host"'
  kill $taken; wait $taken 2>/dev/null
  $forge ask env_protect "{\"project\":\"$name\",\"env\":\"demo\",\"on\":true}" >/dev/null
  is "a protected one needs the typed name" "$(laptop start "{\"project\":\"$name\",\"env\":\"demo\"}")" "type demo to confirm"
  docker restart -t 1 $box >/dev/null; docker exec -d $box node -e "require('http').createServer((q,r)=>r.end('mine')).listen($web)"; sleep 1
  is "a port that is used on the laptop is said" "$(laptop open "{\"project\":\"$name\",\"app\":\"web\"}")" "Port $web is used by another program on this device"
  is "closes" "$(laptop close_here "{\"project\":\"$name\"}")" true; not "and stays closed" "$(box cat /tmp/forge/state.json)" '"outside"'
  # By itself: what runs at home is open on the laptop.
  soon() { for _ in $(seq 30); do case "$(page "${2:-$web}")" in *"$1"*) echo yes; return;; esac; sleep 0.5; done; echo "no: $(page "${2:-$web}")"; }
  $forge env add "$name" open >/dev/null
  docker restart -t 1 $box >/dev/null; $forge stop "$name" >/dev/null; docker exec -d $box forge serve; sleep 3
  $forge start "$name" open >/dev/null 2>&1; sleep 2; is "what the user closed stays closed" "[$(page)]" "[]"
  box forge ask sync "{\"key\":\"$key\",\"on\":true}" >/dev/null; $forge restart "$name" >/dev/null 2>&1
  is "opens by itself when it starts at home" "$(soon '"host"')" yes; is "its api too, same port" "$(soon '"items"' $api)" yes
  is "the page sees the usual address" "$(page)" "\"host\":\"localhost:$web\""
  lan=$(box hostname -i | cut -d' ' -f1); far=$(ip -4 -o addr show scope global | awk '{print $4}' | cut -d/ -f1 | head -1)
  knock() { docker run --rm --network "$1" --entrypoint nc alpine/socat -z -w 2 "$2" "$3" >/dev/null 2>&1 && echo open || echo shut; }
  is "another device on the network can't open the laptop's copy" "$(knock bridge "$lan" $web) $(knock bridge "$lan" $api)" "shut shut"
  is "nor the apps at home" "$(knock bridge "$far" $web) $(knock bridge "$far" $api) $(knock bridge "$(way bridge)" $web)" "shut shut shut"
  is "it only finds the locked door" "$(knock bridge "$(way bridge)" $FORGE_PORT)" open
  is "which tells a stranger nothing" "[$(docker run --rm --entrypoint sh alpine/socat -c "printf 'GET / HTTP/1.1\r\n\r\n' | socat -T 3 - TCP:$(way bridge):$FORGE_PORT" 2>/dev/null | wc -c)]" "[0]"
  is "an unpaired Forge is turned away" "$(docker run --rm -v "$forge:/usr/local/bin/forge:ro" -v "$work/thief:/tmp/forge" -e FORGE_HOME=/tmp/forge node:24 sh -c "forge list >/dev/null; mkdir -p /tmp/forge; echo '{\"computers\":{\"$key\":{\"name\":\"R\",\"addresses\":[\"$(way bridge):$FORGE_PORT\"]}}}' > /tmp/forge/state.json; forge ask overview --computer $key" 2>&1)" "refused this device"
  docker run --rm -v "$work/thief:/t" --entrypoint sh alpine/socat -c 'rm -rf /t/*' >/dev/null 2>&1
  $forge stop "$name" >/dev/null; for _ in $(seq 20); do [ -z "$(page)" ] && break; sleep 0.5; done; is "and closes by itself when it stops" "[$(page)]" "[]"
  docker exec -d $box node -e "const s=require('http').createServer((q,r)=>r.end('mine')).listen($web);setTimeout(()=>process.exit(),14000)"; sleep 0.5
  $forge start "$name" open >/dev/null 2>&1; sleep 1; is "the laptop's own program keeps its port" "$(page)" mine
  is "and it moves back when the port is free" "$(soon '"host"')" yes
  $forge ask remove_device "{\"key\":\"$($forge ask devices | grep -oE '"key":"[0-9a-f]{64}"' | head -1 | cut -d'"' -f4)\"}" >/dev/null
  is "a removed laptop is out" "$(laptop overview '{}')" "refused this device"
  kill $server; wait $server 2>/dev/null; docker rm -f $box >/dev/null; docker network rm $box >/dev/null
}
$part
exit $failed
