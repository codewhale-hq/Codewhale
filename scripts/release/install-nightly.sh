#!/usr/bin/env bash
# Install, update, roll back or remove the Codewhale nightly channel on macOS
# and Linux. The stable `codewhale` command and ~/.codewhale are never touched.
#
#   install-nightly.sh [install|update]   newest nightly (or --version TAG)
#   install-nightly.sh rollback           switch back to the previous nightly
#   install-nightly.sh status             show what is installed
#   install-nightly.sh uninstall          remove the binaries and the command
#
#   --version TAG      nightly-YYYYMMDD-<commit> instead of the newest
#   --from DIR|URL     read the files from a directory or a base URL
#   --allow-unsigned   accept a nightly whose checksum manifest is not signed
#
# Layout: ~/.codewhale-nightly/{versions,current,home} and the command
# ~/.local/bin/codewhale-nightly. CODEWHALE_NIGHTLY_ROOT and
# CODEWHALE_NIGHTLY_BIN move them. Settings and sessions stay in
# ~/.codewhale-nightly/home; set CODEWHALE_NIGHTLY_HOME to use another folder.
set -euo pipefail

repo="codewhale-hq/Codewhale"
root="${CODEWHALE_NIGHTLY_ROOT:-${HOME}/.codewhale-nightly}"
bin_dir="${CODEWHALE_NIGHTLY_BIN:-${HOME}/.local/bin}"
launcher="${bin_dir}/codewhale-nightly"
marker="# codewhale-nightly launcher"
keep=3

die() { echo "codewhale-nightly: $*" >&2; exit 1; }

action="install"
version=""
source_from=""
allow_unsigned=0
case "${1:-}" in
  install|update|rollback|status|uninstall) action="$1"; shift ;;
esac
while [[ "$#" -gt 0 ]]; do
  case "$1" in
    --version) version="${2:?--version needs a tag}"; shift 2 ;;
    --from) source_from="${2:?--from needs a directory or URL}"; shift 2 ;;
    --allow-unsigned) allow_unsigned=1; shift ;;
    -h|--help) sed -n '2,/^set -euo/p' "$0" | sed '$d; s/^# \{0,1\}//'; exit 0 ;;
    *) die "unknown option $1 (see --help)" ;;
  esac
done

case "${root}" in /*) ;; *) die "CODEWHALE_NIGHTLY_ROOT must be an absolute path" ;; esac
case "${bin_dir}" in /*) ;; *) die "CODEWHALE_NIGHTLY_BIN must be an absolute path" ;; esac
case "/${root}/" in */.codewhale-nightly/*) ;; *) die "CODEWHALE_NIGHTLY_ROOT must end in or contain .codewhale-nightly, so the stable updater recognizes the channel" ;; esac

sha256_file() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  else
    shasum -a 256 "$1" | awk '{print $1}'
  fi
}

current_build() {
  [[ -L "${root}/current" ]] || return 1
  basename "$(readlink "${root}/current")"
}

switch_to() {
  local link="${root}/.current.$$"
  ln -s "versions/$1" "${link}"
  mv -fT "${link}" "${root}/current" 2>/dev/null || mv -fh "${link}" "${root}/current" 2>/dev/null || {
    rm -f "${link}"
    ln -sfn "versions/$1" "${root}/current"
  }
}

field() {
  sed -n "s/^  \"$1\": //p" "$2" | head -n1 | sed -e 's/,$//' -e 's/^"//' -e 's/"$//'
}

owned_launcher() {
  [[ -f "${launcher}" && ! -L "${launcher}" ]] && grep -Fqx "${marker}" "${launcher}"
}

case "${action}" in
  status)
    build="$(current_build)" || die "no nightly is installed"
    echo "current: ${build}"
    [[ -f "${root}/previous" ]] && echo "previous: $(cat "${root}/previous")"
    echo "command: ${launcher}"
    echo "settings: ${CODEWHALE_NIGHTLY_HOME:-${root}/home}"
    exit 0
    ;;
  rollback)
    build="$(current_build)" || die "no nightly is installed"
    [[ -f "${root}/previous" ]] || die "there is no earlier nightly to go back to"
    previous="$(cat "${root}/previous")"
    [[ -x "${root}/versions/${previous}/codewhale" ]] || die "${previous} is no longer on disk"
    switch_to "${previous}"
    printf '%s\n' "${build}" > "${root}/previous"
    echo "Now on ${previous}. Run the same command again to return to ${build}; \`codewhale-nightly update\` installs the newest."
    exit 0
    ;;
  uninstall)
    if [[ -e "${launcher}" || -L "${launcher}" ]]; then
      owned_launcher || die "${launcher} is not the nightly launcher; it was not removed"
      rm -f "${launcher}"
    fi
    rm -rf "${root}/versions" "${root}/current" "${root}/previous" "${root}/manage.sh" "${root}/allow-unsigned"
    echo "Removed the nightly binaries. Settings and sessions remain in ${root}/home."
    exit 0
    ;;
esac

case "$(uname -s)/$(uname -m)" in
  Linux/x86_64) asset=codewhale-linux-x64 ;;
  Linux/aarch64|Linux/arm64) asset=codewhale-linux-arm64 ;;
  Darwin/x86_64) asset=codewhale-macos-x64 ;;
  Darwin/arm64) asset=codewhale-macos-arm64 ;;
  *) die "nightlies are built for macOS, Linux and Windows on x64 and arm64, not $(uname -s)/$(uname -m)" ;;
esac
if [[ -e "${launcher}" || -L "${launcher}" ]] && ! owned_launcher; then
  die "${launcher} exists and is not the nightly launcher; move it away or set CODEWHALE_NIGHTLY_BIN"
fi

work="$(mktemp -d)"
trap 'rm -rf "${work}"' EXIT
fetch() {
  if [[ -d "${source_from}" ]]; then
    [[ -f "${source_from}/$1" ]] || return 1
    cp "${source_from}/$1" "${work}/$1"
  else
    curl --proto '=https' --tlsv1.2 -fsSL --retry 3 -o "${work}/$1" "${source_from}/$1"
  fi
}

if [[ -n "${version}" ]] && ! [[ "${version}" =~ ^nightly-[0-9]{8}-[0-9a-f]{12}$ ]]; then
  die "--version must look like nightly-YYYYMMDD-<12 character commit>"
fi
if [[ -z "${source_from}" ]]; then
  if [[ -z "${version}" ]]; then
    releases="$(curl --proto '=https' --tlsv1.2 -fsSL --retry 3 "https://api.github.com/repos/${repo}/releases?per_page=100")" \
      || die "could not read the list of nightlies from GitHub"
    version="$(printf '%s' "${releases}" | tr ',' '\n' \
      | sed -n -e 's/.*"tag_name": *"\([^"]*\)".*/tag \1/p' -e 's/.*"created_at": *"\([^"]*\)".*/at \1/p' \
      | awk '$1 == "tag" {tag = $2} $1 == "at" && tag ~ /^nightly-[0-9]+-[0-9a-f]+$/ {print substr(tag, 9, 8), $2, tag} $1 == "at" {tag = ""}' \
      | sort -r | awk 'length($3) == 29 {print $3; exit}')"
    [[ -n "${version}" ]] || die "no nightly has been published yet"
  fi
  source_from="https://github.com/${repo}/releases/download/${version}"
fi

fetch nightly.json || die "no nightly.json at ${source_from}"
fetch codewhale-artifacts-sha256.txt || die "no checksum manifest at ${source_from}"
expected_of() { awk -v name="$1" '$2 == name {print $1}' "${work}/codewhale-artifacts-sha256.txt"; }
[[ "$(sha256_file "${work}/nightly.json")" == "$(expected_of nightly.json)" ]] || die "nightly.json does not match its checksum; nothing was installed"
build="$(field build "${work}/nightly.json")"
tag="$(field tag "${work}/nightly.json")"
commit="$(field commit "${work}/nightly.json")"
number="$(field version "${work}/nightly.json")"
[[ "$(field schema "${work}/nightly.json")" == codewhale.nightly/1 && "${build}" =~ ^[0-9]+\.[0-9]+\.[0-9]+-nightly\.[0-9]{8}\+[0-9a-f]{12}$ && "${build}" == "${number}+${commit:0:12}" ]] \
  || die "nightly.json is not a manifest this installer understands"
[[ -z "${version}" || "${version}" == "${tag}" ]] || die "asked for ${version} but the files are ${tag}"
if [[ "$(field dry_run "${work}/nightly.json")" != false && ! -d "${source_from}" ]]; then
  die "${tag} is a dry run, not a published nightly"
fi
case "$(field signature_status "${work}/nightly.json")" in
  unsigned*)
    if [[ "${allow_unsigned}" -ne 1 && ! -f "${root}/allow-unsigned" ]]; then
      die "${tag} is not signed. Its checksums match, but nothing proves who built it. Add --allow-unsigned to install it anyway; updates then accept unsigned nightlies too"
    fi
    ;;
  *) die "${tag} is signed in a way this installer cannot check; download the current install-nightly.sh" ;;
esac

if [[ "$(current_build || true)" == "${build}" && -x "${root}/current/codewhale" &&
      -x "${launcher}" && -f "${root}/manage.sh" ]]; then
  echo "Already on the newest nightly: ${build}"
  exit 0
fi

installed_epoch="$(field source_date_epoch "${root}/current/nightly.json" 2>/dev/null || true)"
offered_epoch="$(field source_date_epoch "${work}/nightly.json")"
if [[ "${installed_epoch}" =~ ^[0-9]+$ && "${offered_epoch}" =~ ^[0-9]+$ && "${offered_epoch}" -lt "${installed_epoch}" ]]; then
  echo "Warning: ${build} is older than the installed $(current_build). Installing it anyway; \`codewhale-nightly rollback\` returns." >&2
fi

echo "Downloading ${asset} ${build}..."
fetch "${asset}" || die "could not download ${asset}"
[[ -n "$(expected_of "${asset}")" && "$(sha256_file "${work}/${asset}")" == "$(expected_of "${asset}")" ]] \
  || die "${asset} does not match its checksum; nothing was installed"
fetch install-nightly.sh || die "could not download install-nightly.sh"
[[ "$(sha256_file "${work}/install-nightly.sh")" == "$(expected_of install-nightly.sh)" ]] \
  || die "install-nightly.sh does not match its checksum; nothing was installed"
chmod 0755 "${work}/${asset}"
reported="$("${work}/${asset}" --version)" || die "${asset} does not start on this machine; nothing was installed"
[[ "${reported}" == "codewhale ${number} (${commit:0:12})" ]] \
  || die "the binary reports '${reported}', not ${build}; nothing was installed"

umask 077
mkdir -p "${root}/versions/${build}" "${root}/home" "${bin_dir}"
mv -f "${work}/${asset}" "${root}/versions/${build}/codewhale"
cp "${work}/nightly.json" "${root}/versions/${build}/nightly.json"
mv -f "${work}/install-nightly.sh" "${root}/manage.sh"
[[ "${allow_unsigned}" -ne 1 ]] || : > "${root}/allow-unsigned"
old="$(current_build || true)"
switch_to "${build}"
[[ -z "${old}" || "${old}" == "${build}" ]] || printf '%s\n' "${old}" > "${root}/previous"

quoted_root="$(printf '%q' "${root}")"
quoted_bin="$(printf '%q' "${bin_dir}")"
cat > "${launcher}.$$" <<LAUNCHER
#!/usr/bin/env bash
${marker}
root=${quoted_root}
case "\${1:-}" in
  update|rollback|uninstall|channel)
    export CODEWHALE_NIGHTLY_ROOT="\${root}" CODEWHALE_NIGHTLY_BIN=${quoted_bin}
    ;;
esac
case "\${1:-}" in
  update|rollback|uninstall) exec bash "\${root}/manage.sh" "\$@" ;;
  channel) exec bash "\${root}/manage.sh" status ;;
esac
export CODEWHALE_HOME="\${CODEWHALE_NIGHTLY_HOME:-\${root}/home}"
exec "\${root}/current/codewhale" "\$@"
LAUNCHER
chmod 0755 "${launcher}.$$"
mv -f "${launcher}.$$" "${launcher}"

previous="$(cat "${root}/previous" 2>/dev/null || true)"
kept=0
while IFS= read -r candidate; do
  [[ "${candidate}" == "${build}" || "${candidate}" == "${previous}" ]] && continue
  kept=$((kept + 1))
  [[ "${kept}" -le $((keep - 2)) ]] || rm -rf "${root}/versions/${candidate:?}"
done < <(ls -1t "${root}/versions")

echo "Installed ${build}. Run it with codewhale-nightly; your stable codewhale is unchanged."
case ":${PATH}:" in *":${bin_dir}:"*) ;; *) echo "Add ${bin_dir} to your PATH to use the command." ;; esac
