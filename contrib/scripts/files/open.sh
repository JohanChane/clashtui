#!/bin/sh
# Open an absolute file or directory path with the desktop's default application.
# Usage: open.sh --path PATH
set -eu

. "${CLASHTUI_SCRIPT_DIR:-$(dirname "$0")/..}/lib/clashtui.sh"

parse_open_args "$@"

case "$(uname -s)" in
    Darwin) exec open "$target_path" ;;
    *)
        if [ -z "${DISPLAY:-}" ] && [ -z "${WAYLAND_DISPLAY:-}" ]; then
            fail 'No desktop session; configure edit_file/open_dir with mode: "interactive" for a terminal tool'
        fi
        exec xdg-open "$target_path"
        ;;
esac
