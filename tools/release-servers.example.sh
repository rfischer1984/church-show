# Server settings for official Church Show builds. Copy this file to tools/release-servers.sh
# (which git ignores) and fill it in. The packaging scripts read it when they build the app.
# A build without it doesn't check for updates. Builds never have a sync server filled in: people add
# their own in Church Show.
#
# The update server (Church Show Sync) and the public half of its release key
# (suite-sync release keygen prints it). Leave both empty for a build that doesn't check for updates.
export CHURCH_SHOW_UPDATE_SERVER="https://sync.example.org"
export CHURCH_SHOW_UPDATE_KEY=""
