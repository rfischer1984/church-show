# Sourced by the packaging scripts: reads tools/release-servers.sh when it's there.
# REQUIRE_SERVERS=1 (set by the release scripts) stops the build without it, so an official
# release never goes out without updates.
SERVERS_FILE="$(dirname "$0")/release-servers.sh"
[[ -f "$SERVERS_FILE" ]] || SERVERS_FILE="tools/release-servers.sh"
if [[ -f "$SERVERS_FILE" ]]; then
  source "$SERVERS_FILE"
  echo "==> update server: ${CHURCH_SHOW_UPDATE_SERVER:-none}"
elif [[ -n "${REQUIRE_SERVERS:-}" ]]; then
  echo "error: tools/release-servers.sh is missing. Copy tools/release-servers.example.sh and fill it in." >&2
  exit 1
else
  echo "==> no tools/release-servers.sh: building without update checks"
fi
