#!/usr/bin/env bash
set -Eeuo pipefail
[[ "$(uname -s)" == Darwin ]] || { printf '%s\n' 'This installer is for macOS.' >&2; exit 1; }

here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
source_binary=${1:-"$here/amem"}
[[ -f "$source_binary" ]] || { printf '%s\n' 'Pass the path to the extracted Amem binary.' >&2; exit 1; }
target="$HOME/.local/bin/amem"
agents="$HOME/Library/LaunchAgents"
logs="$HOME/Library/Logs/Amem"
label=io.amem.agent
agent="$agents/$label.plist"
uid=$(id -u)
mkdir -p -- "$(dirname -- "$target")" "$agents" "$logs"
install -m 755 -- "$source_binary" "$target"
xattr -d com.apple.quarantine "$target" 2>/dev/null || true

pending=$(mktemp "$agents/.amem.XXXXXX")
trap 'rm -f -- "$pending"' EXIT
xml() { printf '%s' "$1" | sed -e 's/&/\&amp;/g' -e 's/</\&lt;/g' -e 's/>/\&gt;/g'; }
cat > "$pending" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>Label</key><string>$label</string>
<key>ProgramArguments</key><array><string>$(xml "$target")</string><string>up</string></array>
<key>RunAtLoad</key><true/>
<key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>
<key>StandardOutPath</key><string>$(xml "$logs/stdout.log")</string>
<key>StandardErrorPath</key><string>$(xml "$logs/stderr.log")</string>
</dict></plist>
EOF
plutil -lint "$pending"
launchctl bootout "gui/$uid/$label" 2>/dev/null || true
mv -f -- "$pending" "$agent"
launchctl bootstrap "gui/$uid" "$agent"
printf '%s\n' 'Amem is starting at http://127.0.0.1:47319/'
