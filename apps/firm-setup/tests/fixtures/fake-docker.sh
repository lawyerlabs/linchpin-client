#!/usr/bin/env bash
# Stands in for Docker in the tests of src/stack.rs. State is in files in the stack folder:
#   fake.running  the release that runs            fake.log  the calls
#   fake.services  the services of a rendered packaged project, which keeps its data in data/
#   fake.variables  the last word of each Compose call, and the app image that it got
#   fake.share-health, fake.canlii-health  the health of these services
#   fake.guard-unaware  runtime images that refuse the guarded start argument
#   fake.guard-interrupt  one rollback step that fails after its effect
#   fake.device-failure  the app image and device name that report an exited device
#   fake.leftover  a container that an interrupted Compose left; a start fails until it is removed
#   fake.bad      images that change data and fail fake.fail  calls that fail (one pattern a line)
#   fake.free     the free space that the copy steps see
#   fake.images   the images that `docker image load` added. In the tests, an archive has only its image ID
#   fake.app-*    the image of each app that runs   fake.bad-apps  app images that change data and fail
# The copy steps run for real, on the real folders.
set -eu
if [ "$1" = image ]; then
  shift
  echo "image $1 ${*: -1}" >>fake.log
  touch fake.images
  case "$1" in
    load) cat "${*: -1}" >>fake.images ;;
    rm) grep -vxF "${*: -1}" fake.images >fake.images.new || true; mv fake.images.new fake.images ;;
    inspect) grep -qxF "${*: -1}" fake.images
      echo "{\"Id\":\"${*: -1}\",\"Os\":\"linux\",\"Architecture\":\"$(cat fake.processor 2>/dev/null || echo amd64)\"}" ;;
  esac
  exit
fi
if [ "$2" = --project-name ]; then
  project=$3
  test "$4 $5" = "--file compose.json"
  shift 5
  own=$PWD
  app=${own##*/}
  state="data/apps/$app/state"
  if [ "$app" = draft ]; then state=data/draft-state; fi
  image=$(grep -o '"image": "sha256:[0-9a-f]*"' compose.json | cut -d'"' -f4)
  cd ../../..
  test "$project" = "test-stack-$app"
  echo "$app $1" >>fake.log
  if [ -e fake.fail ] && grep -qxF -- "$app $1" fake.fail; then exit 1; fi
  case "$1" in
    up)
      grep -qxF "$image" fake.images
      echo "$image" >"fake.app-$app"
      echo "$image" >>"$state/started"
      if [ -e fake.bad-apps ] && grep -qxF "$image" fake.bad-apps; then
        echo broken >"$state/books"
        rm "fake.app-$app"
        exit 1
      fi ;;
    stop | down) rm -f "fake.app-$app" ;;
    ps) if [ -e "fake.app-$app" ]; then
      echo '{"Service":"net","State":"running","Health":"","Image":"nginx"}'
      echo '{"Service":"gate","State":"running","Health":"","Image":"nginx"}'
      echo "{\"Service\":\"app\",\"State\":\"running\",\"Health\":\"healthy\",\"Image\":\"$(cat "fake.app-$app")\"}"
    fi ;;
  esac
  exit
fi
if [ "$1" = rm ]; then exit 0; fi
if [ "$1" = volume ]; then
  # fake.volume is the description of the one volume that exists, and fake.volume-name is its name.
  if [ -e fake.volume ]; then if [ "$2" = ls ]; then cat fake.volume-name 2>/dev/null || echo test-stack_canlii-key; else cat fake.volume; fi; fi
  exit
fi
if [ "$1" = run ]; then
  rollback=
  guard=
  setup=
  mounts=()
  while [ "$1" != --entrypoint ]; do
    case "$1" in
      type=bind,source=*,target=/rollback) rollback=${1#type=bind,source=}; rollback=${rollback%,target=/rollback} ;;
      type=bind,source=*,target=/restore-guard) guard=${1#type=bind,source=}; guard=${guard%,target=/restore-guard} ;;
      type=bind,source=*,target=/setup-data,readonly) setup=${1#type=bind,source=}; setup=${setup%,target=/setup-data,readonly} ;;
      type=bind,source=*,target=/live/*) mounts+=("${1#type=bind,source=}") ;;
    esac
    shift
  done
  step=
  stack=${rollback%/.release/*}
  script=${5}
  case "$script" in *'df --output'*) step=space ;; *'rm -rf /rollback/data; mkdir'*) step=save ;; *-delete*) step=restore ;; *'rm -- "$marker"'*) step=clear ;; *) step=discard ;; esac
  echo "copy $step" >>"$stack/fake.log"
  if [ -e "$stack/fake.fail" ] && grep -qx "copy $step" "$stack/fake.fail"; then exit 1; fi
  live=$(mktemp -d)
  trap 'rm -rf "$live"' EXIT
  for mount in "${mounts[@]}"; do ln -s "${mount%,target=*}" "$live/${mount##*/live/}"; done
  script=${script//\/live\//$live/}
  script=${script//\/rollback/$rollback}
  if [ -n "$guard" ]; then
    script=${script//\/restore-guard/$guard}
    script=${script//\/setup-data/$setup}
    if { [ "$step" = restore ] || [ "$step" = clear ]; } && [ -r "$stack/fake.guard-interrupt" ]; then
      case "$(cat "$stack/fake.guard-interrupt")" in
        mark) failure='sync() { command sync "$@"; exit 73; }' ;;
        delete) failure='find() { command find "$@"; exit 73; }' ;;
        copy) failure='cp() { command cp "$@"; exit 73; }' ;;
        verify) failure='diff() { command diff "$@"; exit 73; }' ;;
        sync) failure='sync() { command sync "$@"; case "$2" in */restore-guard) ;; *) exit 73 ;; esac; }' ;;
        clear) if [ "$step" = clear ]; then failure='rm() { exit 73; }'; else failure=; fi ;;
        after-clear) if [ "$step" = clear ]; then failure='rm() { command rm "$@"; command sync -f "$guard"; exit 73; }'; else failure=; fi ;;
        *) failure= ;;
      esac
      script="$failure
$script"
    fi
  fi
  # fake.free replaces the free space of the disk, in KiB.
  if [ -e "$stack/fake.free" ]; then script="df() { echo Avail; cat '$stack/fake.free'; }
$script"; fi
  /bin/sh -c "$script"
  exit
fi

shift
echo "$*" >>fake.log
echo "${*: -1} ${LINCHPIN_RELEASE_APP_IMAGE-none}" >>fake.variables
if [ -e fake.fail ] && grep -qxF -- "$*" fake.fail; then exit 1; fi
value() { sed -n "s/^LINCHPIN_RELEASE_$1_IMAGE=//p" .env; }
device_state() {
  if [ -e fake.device-failure ] && grep -qxF -- "$app $1" fake.device-failure; then echo exited; else echo running; fi
}
case "$*" in
  "--profile * config --format json")
    sed -e "s|@STACK@|$PWD|g" -e "s|@APP@|${LINCHPIN_RELEASE_APP_IMAGE-}|g" -e "s|@AUTH@|${LINCHPIN_RELEASE_AUTH_IMAGE-}|g" \
      -e "s|@DIGEST@|@sha256:0|g" -e "s|@PLUGINS@|${LINCHPIN_RELEASE_PLUGINS_IMAGE-}|g" \
      -e "s|@INIT@|${LINCHPIN_RELEASE_INIT_IMAGE-}|g" -e "s|@BACKUP@|${LINCHPIN_RELEASE_BACKUP_IMAGE-}|g" \
      -e "s|@SHARE@|${LINCHPIN_RELEASE_SHARE_IMAGE-}|g" -e "s|@DRAFT@|${LINCHPIN_RELEASE_DRAFT_IMAGE-}|g" \
      -e "s|@CANLII@|${LINCHPIN_RELEASE_CANLII_IMAGE-}|g" fake.project.json ;;
  run\ --rm\ --name\ *\ backup)
    if [ -e fake.fail ] && grep -qxF -- backup fake.fail; then exit 1; fi ;;
  "config --services")
    if [ -e fake.services ]; then cat fake.services; exit; fi
    printf '%s\n' edge app auth plugins canlii
    if [ -e fake.guarded ]; then echo net; fi
    if [ ! -e fake.optional ]; then echo draft; fi
    if grep -q @SHARE@ fake.project.json; then echo share; fi
    if grep -q '"guard-init"' fake.project.json; then echo guard-init; fi
    if grep -q '"share-edge"' fake.project.json; then echo share-edge; fi ;;
  "--profile * stop") rm -f fake.running ;;
  "--profile * rm --force") rm -f fake.leftover ;;
  up\ *)
    if [ -e fake.leftover ]; then exit 1; fi
    if [ -e fake.guarded ] && { [ -e data/restore-guard/.restore-incomplete ] || [ -L data/restore-guard/.restore-incomplete ]; }; then
      exit 1
    fi
    app=$(value APP)
    echo "${LINCHPIN_RELEASE_APP_IMAGE-}" >>fake.up-images
    if grep -q '"guard-init"' fake.project.json && [ -e fake.guard-unaware ]; then
      if grep -qxF -- "$app" fake.guard-unaware || grep -qxF -- "$(value AUTH)" fake.guard-unaware; then
        exit 1
      fi
    fi
    data=
    if [ -e fake.services ]; then data=data/; fi
    echo "$app" >>"$data"auth-state/started
    if [ -e fake.bad ] && grep -qxF "$app" fake.bad; then
      echo broken >"$data"auth-state/users.db
      echo broken >"$data"plugins-vault-key/written-by-new-release
      rm -r "$data"plugins-state/receipt
      echo broken >"$data"draft-state/key
      if [ -e "$data"mail-config ]; then echo broken >"$data"mail-config/mail.json; fi
      if [ -e "$data"share-state ]; then echo broken >"$data"share-state/share.sqlite; fi
      exit 1
    fi
    printf '%s\n' "$app" "$(value AUTH)" "$(value PLUGINS)" "$(value DRAFT)" "$(value CANLII)" "$(value BACKUP)" >fake.running ;;
  "ps --all --format json")
    if [ -e fake.running ]; then
      { read -r app; read -r auth; read -r plugins; read -r draft; read -r canlii; read -r backup; } <fake.running
      if [ -e fake.services ]; then
        while read -r service; do
          image=nginx health=
          case "$service" in
            app) image=$app health=healthy ;;
            auth) image=$auth health=healthy ;;
            plugins) image=$plugins health=healthy ;;
            canlii) image=$canlii health=healthy ;;
            share) image=$(value SHARE) health=healthy ;;
            guard-init) image=$backup ;;
          esac
          echo "{\"Service\":\"$service\",\"State\":\"$(device_state "$service")\",\"Health\":\"$health\",\"Image\":\"$image\"}"
        done <fake.services
        exit
      fi
      echo "{\"Service\":\"edge\",\"State\":\"$(device_state edge)\",\"Health\":\"\",\"Image\":\"nginx\"}"
      if [ -e fake.guarded ]; then echo '{"Service":"net","State":"running","Health":"","Image":"nginx"}'; fi
      if grep -q '"share-edge"' fake.project.json; then
        echo "{\"Service\":\"share-edge\",\"State\":\"$(device_state share-edge)\",\"Health\":\"\",\"Image\":\"nginx\"}"
      fi
      echo "{\"Service\":\"app\",\"State\":\"running\",\"Health\":\"healthy\",\"Image\":\"$app\"}"
      echo "{\"Service\":\"auth\",\"State\":\"running\",\"Health\":\"healthy\",\"Image\":\"$auth\"}"
      echo "{\"Service\":\"plugins\",\"State\":\"running\",\"Health\":\"healthy\",\"Image\":\"$plugins\"}"
      echo "{\"Service\":\"draft\",\"State\":\"running\",\"Health\":\"healthy\",\"Image\":\"$draft\"}"
      echo "{\"Service\":\"canlii\",\"State\":\"running\",\"Health\":\"$(cat fake.canlii-health 2>/dev/null || echo healthy)\",\"Image\":\"$canlii\"}"
      echo "{\"Service\":\"share\",\"State\":\"running\",\"Health\":\"$(cat fake.share-health 2>/dev/null || echo healthy)\",\"Image\":\"$(value SHARE)\"}"
      if grep -q '"guard-init"' fake.project.json; then
        echo "{\"Service\":\"guard-init\",\"State\":\"running\",\"Health\":\"\",\"Image\":\"$backup\"}"
      fi
    fi ;;
  *) echo "unexpected call: $*" >&2; exit 64 ;;
esac
