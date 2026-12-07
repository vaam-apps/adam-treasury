#!/usr/bin/env bash
# The image scan CI runs: Trivy on a built image, before anything is pushed. A fixable HIGH or CRITICAL finding fails it.
#
#   tools/image-scan.sh IMAGE.tar   an image saved with `docker save`
#   tools/image-scan.sh REF         an image Trivy can pull anonymously, for example a published one
#
# Trivy is the pinned release binary, checked against the release's sha256, not a third-party action. The table is
# printed and, on GitHub Actions, written to the job summary. Change the pin here only: ci.yml and release.yml call this script.
set -euo pipefail
cd "$(dirname "$0")/.."

TRIVY_VERSION=0.70.0
# The sha256 of each archive, from the release's trivy_${TRIVY_VERSION}_checksums.txt.
TRIVY_SHA256_AMD64=8b4376d5d6befe5c24d503f10ff136d9e0c49f9127a4279fd110b727929a5aa9
TRIVY_SHA256_ARM64=2f6bb988b553a1bbac6bdd1ce890f5e412439564e17522b88a4541b4f364fc8d

target=${1:?usage: tools/image-scan.sh IMAGE.tar|REF}

install_trivy() {
  if command -v trivy >/dev/null 2>&1 && [ "$(trivy --version | sed -n 1p)" = "Version: ${TRIVY_VERSION}" ]; then
    return
  fi
  local asset sha
  case "$(uname -s)-$(uname -m)" in
    Linux-x86_64) asset=Linux-64bit sha=${TRIVY_SHA256_AMD64} ;;
    Linux-aarch64 | Linux-arm64) asset=Linux-ARM64 sha=${TRIVY_SHA256_ARM64} ;;
    *) echo "Install Trivy ${TRIVY_VERSION} (https://trivy.dev), or run this on Linux." >&2; exit 1 ;;
  esac
  command -v curl >/dev/null 2>&1 || { echo "curl is not installed." >&2; exit 1; }
  local dir="${RUNNER_TEMP:-${TMPDIR:-/tmp}}/trivy-${TRIVY_VERSION}"
  mkdir -p "${dir}"
  curl -sSfL -o "${dir}/trivy.tar.gz" \
    "https://github.com/aquasecurity/trivy/releases/download/v${TRIVY_VERSION}/trivy_${TRIVY_VERSION}_${asset}.tar.gz"
  echo "${sha}  ${dir}/trivy.tar.gz" | sha256sum -c -
  tar -xzf "${dir}/trivy.tar.gz" -C "${dir}" trivy
  export PATH="${dir}:${PATH}"
}

echo "==> Install Trivy ${TRIVY_VERSION}"
install_trivy

args=(image --skip-version-check --scanners vuln --ignore-unfixed --severity HIGH,CRITICAL --exit-code 1 --format table)
case "${target}" in
  *.tar) args+=(--input "${target}") ;;
  *) args+=("${target}") ;;
esac

echo "==> Trivy: fixable HIGH and CRITICAL vulnerabilities in ${target##*/}"
report="$(mktemp)"
status=0
trivy "${args[@]}" --output "${report}" || status=$?
cat "${report}"
if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
  {
    echo "### Trivy ${TRIVY_VERSION} ($(uname -m)): fixable HIGH and CRITICAL vulnerabilities"
    echo
    if [ "${status}" -eq 0 ]; then echo "None found."; else echo "The scan failed (exit ${status})."; fi
    echo
    echo '```text'
    cat "${report}"
    echo '```'
  } >> "${GITHUB_STEP_SUMMARY}"
fi
exit "${status}"
