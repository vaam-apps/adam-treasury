#!/bin/sh
# render-check.sh RENDER [--require-digest]
#
# What a render of the chart (`helm template` output, a file) must hold, whatever the values:
#   - no Secret object: the chart holds no secret, it names one;
#   - no credential in a URL (`scheme://user:password@`) anywhere in the render;
#   - the database URL is a file from a Secret volume (`secretName`, an item at `url`), mounted where the configuration
#     file says, and the pod has no `OPENBILLING_` variable at all: the service reads one file (ADR 0014);
#   - every image is pinned: a fixed tag that is not `latest` or `edge`, or a digest; with --require-digest, every
#     image carries `@sha256:` and 64 hex digits (the chart release.yml publishes, and tests/values/full.yaml).
#
# POSIX sh, grep and awk only, so it runs the same on a laptop and in CI. Called by check.sh and release.yml.

set -eu

render=${1:?usage: render-check.sh RENDER [--require-digest]}
require_digest=no
[ "${2:-}" = "--require-digest" ] && require_digest=yes

failed=0
fail() {
    printf 'render-check: %s: %s\n' "$render" "$1" >&2
    failed=1
}

[ -s "$render" ] || { fail "the render is empty"; exit 1; }

if grep -Eq '^kind:[[:space:]]*Secret[[:space:]]*$' "$render"; then
    fail "renders a Secret; the chart must only name an existing one"
fi

# A URL with a password in it. Matches `postgres://u:p@h`, `https://u:p@h`, quoted or not.
if grep -Eq '[a-z][a-z0-9+.-]*://[^/@[:space:]"'"'"']*:[^/@[:space:]"'"'"']*@' "$render"; then
    fail "holds a URL with a credential in it"
fi

# No variable of the service: its whole configuration is the file `--config` names (ADR 0014).
if grep -Eq -- '-[[:space:]]+name:[[:space:]]+OPENBILLING_' "$render"; then
    fail "sets an OPENBILLING_ variable; the service reads none"
fi
if ! grep -Eq -- '^[[:space:]]+-[[:space:]]+--config[[:space:]]*$' "$render"; then
    fail "does not start serve with --config"
fi

# The database URL: a volume from a Secret, with one item at `url`, mounted at /etc/openbilling/secrets/database.
if ! awk '
    /^[[:space:]]+- name: database[[:space:]]*$/ { v = 1; next }
    v && /^[[:space:]]+secretName:[[:space:]]+[^[:space:]]+[[:space:]]*$/ { secret = 1 }
    v && /^[[:space:]]+path:[[:space:]]+url[[:space:]]*$/ { item = 1 }
    /^[[:space:]]+- mountPath:[[:space:]]+\/etc\/openbilling\/secrets\/database[[:space:]]*$/ { m = 1 }
    /^[[:space:]]+- name:/ && !/name: database[[:space:]]*$/ { v = 0 }
    END { exit (secret && item && m) ? 0 : 1 }
' "$render"; then
    fail "the database URL is not a file from a Secret volume mounted at /etc/openbilling/secrets/database"
fi

# Images.
images=$(grep -E '^[[:space:]]*(-[[:space:]]+)?image:[[:space:]]' "$render" | sed -E 's/^[[:space:]]*(-[[:space:]]+)?image:[[:space:]]*//; s/^"//; s/"[[:space:]]*$//' || true)
[ -n "$images" ] || fail "renders no image"
for image in $images; do
    case $image in
        *@sha256:*)
            digest=${image##*@sha256:}
            printf '%s' "$digest" | grep -Eq '^[0-9a-f]{64}$' || fail "image $image: the digest is not 64 hex digits"
            ref=${image%@sha256:*}
            ;;
        *)
            [ "$require_digest" = yes ] && fail "image $image carries no digest"
            ref=$image
            ;;
    esac
    # The tag is what follows the last `:` after the last `/` (a registry port is not a tag).
    name=${ref##*/}
    case $name in
        *:*) tag=${name##*:} ;;
        *) tag="" ;;
    esac
    case $tag in
        "") fail "image $image has no tag" ;;
        latest) fail "image $image is tagged latest" ;;
        edge)
            case $image in
                *@sha256:*) ;;
                *) fail "image $image is tagged edge with no digest" ;;
            esac
            ;;
    esac
done

if [ "$failed" -ne 0 ]; then
    exit 1
fi
printf 'render-check: %s: ok (%s)\n' "$render" "$(printf '%s\n' "$images" | sort -u | tr '\n' ' ')"
