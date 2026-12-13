#!/usr/bin/env bash
# Explicit deployment experiment only. Never run by default tests.
set -euo pipefail
if [[ ${1-} != --authorize-openai-subscription-smoke ]]; then
  printf '%s\n' 'Inert: explicit --authorize-openai-subscription-smoke is required.'
  exit 0
fi
if [[ $# -gt 2 || (${2-} != '' && ${2-} != --cancel) ]]; then exit 2; fi
umask 077
binary="$(pwd)/target/debug/examples/pi_subscription_smoke"
[[ -x "$binary" ]] || { printf '%s\n' 'Build the Rust smoke example first.' >&2; exit 1; }
image='sha256:fbebf2809fcdd29d80b978f65095dfc1d72220170f70feedab3d39d5fdfe50df'
docker=(/usr/bin/docker --host unix:///var/run/docker.sock)
bundle=$(mktemp -d /tmp/adm-smoke-bundle-XXXXXXXX)
artifacts=$(mktemp -d /tmp/adm-smoke-evidence-XXXXXXXX)
lease=''; container=''; volume=''
cleanup() {
  local failed=0
  if [[ -n "$container" ]]; then if "${docker[@]}" rm --force "$container" >/dev/null 2>&1; then container=''; else failed=1; fi; fi
  if [[ -n "$volume" ]]; then if "${docker[@]}" volume rm --force "$volume" >/dev/null 2>&1; then volume=''; else failed=1; fi; fi
  if [[ -n "$lease" ]]; then rm -f -- "$lease"; fi
  rm -rf -- "$bundle"
  if [[ $failed -ne 0 ]]; then printf '%s\n' 'Owned container/volume cleanup unconfirmed.' >&2; return 1; fi
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
lease=$("$binary" --export-approved-access-lease)
cp -- "$binary" "$bundle/host"
cp -- "$lease" "$bundle/access.json"
rm -f -- "$lease"; lease=''
volume=$("${docker[@]}" volume create --label adm.subscription-smoke=true)
args=(--authorize-openai-subscription-smoke --credential-source /opt/adm-smoke/access.json --container-id-file /opt/adm-smoke/container-id)
if [[ ${2-} == --cancel ]]; then args+=(--cancel); fi
container=$("${docker[@]}" create --pull never --user "$(id -u):$(id -g)" --cap-drop ALL --security-opt no-new-privileges --pids-limit 64 --network bridge --tmpfs /tmp:rw,nosuid,nodev,size=64m --mount "type=volume,source=$volume,target=/evidence" --entrypoint /usr/bin/timeout "$image" --signal=TERM --kill-after=3s 300 /opt/adm-smoke/host "${args[@]}")
printf '%s\n' "$container" > "$bundle/container-id"
# Preserve private-file ownership for the unprivileged smoke user.
# No host login, repository, socket, or source tree is mounted or copied.
mkdir -m 700 "$bundle/data"
"${docker[@]}" cp --archive "$bundle" "$container:/opt/adm-smoke"
"${docker[@]}" cp --archive "$bundle/data" "$container:/evidence/owned"
rm -rf -- "$bundle"; mkdir -m 700 "$bundle"
set +e
"${docker[@]}" start --attach "$container"
attach_status=$?
exit_status=$("${docker[@]}" wait "$container")
set -e
"${docker[@]}" logs "$container" > "$artifacts/host.log" 2>&1
"${docker[@]}" cp "$container:/evidence/." "$artifacts/"
printf 'Private evidence copied to: %s\nContainer exit: %s; attach exit: %s\n' "$artifacts" "$exit_status" "$attach_status"
# Cleanup is mandatory even after an inconclusive/failed native experiment.
cleanup
printf '%s\n' '{"container_removed":true,"volume_removed":true,"repository_mount":false,"socket_mount":false,"image_pulled":false,"privileged":false}' > "$artifacts/cleanup.json"
trap - EXIT
