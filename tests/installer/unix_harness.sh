#!/usr/bin/env bash
installer_path="$1"
shift

# shellcheck source=../../installs/install
source "$installer_path"

installation_dir() {
  case "$1:$2" in
    user:*) printf '%s/.local/clashtui' "$HOME" ;;
    *) printf '%s' "$MOCK_SYS_DIR" ;;
  esac
}

service_dir() {
  case "$1:$2" in
    user:systemd) printf '%s/systemd/user' "${XDG_CONFIG_HOME:-$HOME/.config}" ;;
    user:openrc) printf '%s/rc/init.d' "${XDG_CONFIG_HOME:-$HOME/.config}" ;;
    system:systemd|system:openrc) printf '%s' "$MOCK_SYS_SERVICE_DIR" ;;
    *) die "unexpected service_dir $1:$2" ;;
  esac
}

cli_link_path() {
  case "$1" in
    user) printf '%s/.local/bin/clashtui' "$HOME" ;;
    system) printf '%s/clashtui' "$MOCK_SYS_BIN_DIR" ;;
  esac
}

create_system_account() { :; }
fix_config_permissions() { :; }
need_group_relogin() { return 1; }

orig_remove_service=$(declare -f remove_service)
eval "real_${orig_remove_service}"
remove_service() {
  if [ "$3" = system ]; then
    rm -f -- "$4/$(service_filename "$1" "$2")"
  else
    real_remove_service "$@"
  fi
}

main "$@"
