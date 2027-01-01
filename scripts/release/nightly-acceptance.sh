#!/usr/bin/env bash
# Install a nightly set in a disposable home beside a stand-in stable install,
# then run, update, refuse a bad download, roll back and uninstall it.
#
# Usage: nightly-acceptance.sh <directory with the assembled nightly set>
set -euo pipefail

files="$(cd "${1:?usage: $0 <nightly set directory>}" && pwd)"
installer="${files}/install-nightly.sh"
home="$(mktemp -d)"
trap 'chmod -R u+w "${home}"; rm -rf "${home}"' EXIT
export HOME="${home}" CODEWHALE_TELEMETRY=0 DO_NOT_TRACK=1
unset CODEWHALE_HOME CODEWHALE_NIGHTLY_ROOT CODEWHALE_NIGHTLY_BIN CODEWHALE_NIGHTLY_HOME
root="${HOME}/.codewhale-nightly"
command="${HOME}/.local/bin/codewhale-nightly"
fail() { echo "nightly acceptance: $*" >&2; exit 1; }
step() { echo "== $*"; }

mkdir -p "${HOME}/.local/bin" "${HOME}/.codewhale"
printf 'stable binary\n' > "${HOME}/.local/bin/codewhale"
printf 'stable settings\n' > "${HOME}/.codewhale/config.toml"
stable_state() { (cd "${HOME}" && find .local/bin/codewhale .codewhale -type f -exec cksum {} +); }
before="$(stable_state)"

step "an unsigned nightly needs an explicit yes"
if bash "${installer}" --from "${files}" >/dev/null 2>&1; then fail "installed an unsigned nightly without --allow-unsigned"; fi
[[ ! -e "${command}" ]] || fail "a refused install left the command behind"

step "install"
bash "${installer}" --from "${files}" --allow-unsigned
version="$(sed -n 's/^  "version": "\(.*\)",$/\1/p' "${files}/nightly.json")"
commit="$(sed -n 's/^  "commit": "\(.*\)",$/\1/p' "${files}/nightly.json")"
[[ "$("${command}" --version)" == "codewhale ${version} (${commit:0:12})" ]] || fail "wrong version: $("${command}" --version)"

step "the binary uses its own home and refuses the stable updater"
"${command}" eval >/dev/null || fail "the offline eval failed"
if stable_update="$(CODEWHALE_HOME="${root}/home" "${root}/current/codewhale" update --check 2>&1 </dev/null)"; then :; fi
grep -Fq 'codewhale-nightly update' <<< "${stable_update}" || fail "the binary does not name its own updater: ${stable_update}"

step "update is a no-op on the newest build"
"${command}" update --from "${files}" | grep -Fq 'Already on the newest nightly' || fail "update reinstalled the same build"

step "reinstall restores a missing command or manager"
for missing in "${command}" "${root}/manage.sh"; do
  rm -f "${missing}"
  bash "${installer}" --from "${files}"
  channel="$("${command}" channel)"
  grep -Fq "current: ${version}+${commit:0:12}" <<< "${channel}" || fail "reinstall did not repair ${missing}"
done

step "a corrupted download changes nothing"
bad="${home}/bad"
cp -R "${files}" "${bad}"
sum() { if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1"; else shasum -a 256 "$1"; fi | awk '{print $1}'; }
case "$(uname -s)/$(uname -m)" in
  Linux/x86_64) asset=codewhale-linux-x64 ;;
  Linux/*) asset=codewhale-linux-arm64 ;;
  Darwin/x86_64) asset=codewhale-macos-x64 ;;
  *) asset=codewhale-macos-arm64 ;;
esac
next="$(printf '%s' "${commit:0:12}" | tr '0-9a-f' '1-9a-f0')"
sed -e "s/${commit:0:12}/${next}/g" "${files}/nightly.json" > "${bad}/nightly.json"
sed -e "s/^[0-9a-f]*  nightly.json\$/$(sum "${bad}/nightly.json")  nightly.json/" \
  "${files}/codewhale-artifacts-sha256.txt" > "${bad}/codewhale-artifacts-sha256.txt"
printf 'x' >> "${bad}/${asset}"
if "${command}" update --from "${bad}" >/dev/null 2>&1; then fail "installed a binary that does not match its checksum"; fi
[[ "$(basename "$(readlink "${root}/current")")" == "${version}+${commit:0:12}" ]] || fail "a refused update moved the current build"

step "rollback"
if "${command}" rollback >/dev/null 2>&1; then fail "rolled back with no earlier nightly"; fi
earlier="${version%.*}.20200101+000000000000"
mkdir -p "${root}/versions/${earlier}"
printf '#!/bin/sh\necho earlier\n' > "${root}/versions/${earlier}/codewhale"
chmod +x "${root}/versions/${earlier}/codewhale"
printf '%s\n' "${earlier}" > "${root}/previous"
"${command}" rollback
[[ "$("${command}" --version)" == earlier ]] || fail "rollback did not switch builds"
"${command}" rollback >/dev/null
[[ "$("${command}" --version)" == "codewhale ${version} "* ]] || fail "rolling back twice did not return"

step "uninstall keeps settings"
touch "${root}/allow-unsigned"
"${command}" uninstall
[[ ! -e "${root}/allow-unsigned" ]] || fail "uninstall kept the consent for unsigned nightlies"
[[ ! -e "${command}" && ! -e "${root}/versions" && -d "${root}/home" ]] || fail "uninstall removed the wrong files"
[[ "$(stable_state)" == "${before}" ]] || fail "the stable install changed"
echo "nightly acceptance passed for ${version}+${commit:0:12}"
