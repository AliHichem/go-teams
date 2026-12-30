#!/bin/sh
# Installs or removes the go-teams binary (built from this checkout with cargo).
# Modelled on contrib/psmem/install.sh: no root, nothing installed until every
# build tool is present, build output shown only on failure, arrow-key menus
# on a terminal and numbered prompts otherwise.
set -eu

PREFIX=${PREFIX:-$HOME/.local}
bindir=$PREFIX/bin
icondir=$PREFIX/share/icons/hicolor/scalable/apps
pngdir=$PREFIX/share/icons/hicolor/512x512/apps
appdir=$PREFIX/share/applications
name=go-teams
repo=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
repo_version=$(sed -n 's/^version = "\([^"]*\)"/v\1/p' "$repo/Cargo.toml" | head -n 1)
[ -n "$repo_version" ] || repo_version='v?'

# Colour only when stderr is a terminal (choose() prints its menu there while
# stdout is captured); NO_COLOR disables it, as in the implementations.
if [ -z "${NO_COLOR+x}" ] && [ -t 2 ] && [ "${TERM:-dumb}" != dumb ]; then
	esc=$(printf '\033')
	c_bold="$esc[1m"
	c_dim="$esc[2m"
	c_green="$esc[32m"
	c_yellow="$esc[33m"
	c_red="$esc[31m"
	c_reset="$esc[0m"
else
	c_bold=
	c_dim=
	c_green=
	c_yellow=
	c_red=
	c_reset=
fi

usage() {
	cat <<EOF
usage: install.sh [install|uninstall]

Builds $name from this checkout (cargo build --release) and installs it to
\$PREFIX/bin (default ~/.local/bin). The installer does not install compilers:
it checks cargo and a C compiler first (the bundled SQLite build needs one)
and lists all missing tools before building anything. Nothing is installed
with root. Without arguments, asks interactively (requires a terminal).
EOF
}

die() {
	printf '%sinstall.sh:%s %s\n' "$c_red" "$c_reset" "$*" >&2
	exit 1
}

ok() {
	printf '%s✓%s %s\n' "$c_green" "$c_reset" "$*"
}

warn() {
	printf '%s!%s %s\n' "$c_yellow" "$c_reset" "$*"
}

# Version of the installed binary ("v1.0.0"), or "unknown" when it predates
# --version; empty when nothing is installed.
installed_version() {
	[ -x "$bindir/$name" ] || return 0
	v=$("$bindir/$name" --version 2>/dev/null | head -n 1) || v=
	case $v in
	"$name "*) printf 'v%s\n' "${v#"$name "}" ;;
	*) printf 'unknown\n' ;;
	esac
}

# Shown only on a terminal, so piped or CI runs stay plain.
header() {
	if [ -t 0 ] || [ -t 1 ] || [ -t 2 ]; then
		printf '%sgo-teams installer%s\n' "$c_bold" "$c_reset"
		printf '%s  bin:    %s\n  prefix: %s%s\n' "$c_dim" "$bindir" "$PREFIX" "$c_reset"
		inst=$(installed_version)
		if [ -n "$inst" ]; then
			if [ "$inst" != "$repo_version" ]; then
				printf '  %sinstalled: %s %s at %s (this checkout: %s)%s\n' "$c_green" "$name" "$inst" "$bindir/$name" "$repo_version" "$c_reset"
			else
				printf '  %sinstalled: %s %s at %s%s\n' "$c_green" "$name" "$inst" "$bindir/$name" "$c_reset"
			fi
		else
			printf '  %sinstalled: none%s\n' "$c_dim" "$c_reset"
		fi
	fi
}

# Extra annotation for a menu option.
menu_note() {
	inst=$(installed_version)
	inst_note='not installed'
	if [ -n "$inst" ]; then
		inst_note="already installed ($inst)"
		if [ "$inst" != "$repo_version" ]; then
			inst_note="$inst_note, checkout is $repo_version"
		fi
	fi
	case $1 in
	install)
		notes=
		for tool in cargo "${CC:-cc}"; do
			if command -v "$tool" >/dev/null 2>&1; then
				notes="$notes $tool ok,"
			else
				notes="$notes $tool missing,"
			fi
		done
		printf '%s; %s' "${notes%,}" "$inst_note"
		;;
	uninstall) printf '%s' "$inst_note" ;;
	esac
}

# --- Interactive prompts -------------------------------------------------
# Raw mode (arrow keys, redraw in place) when stdin/stderr are TTYs and
# stty/dd/od exist; otherwise numbered prompts. Menus go to stderr because
# callers capture the result from stdout via $(...).

menu_raw_ok() {
	[ -t 0 ] && [ -t 2 ] && [ "${TERM:-dumb}" != dumb ] &&
		command -v stty >/dev/null 2>&1 && command -v dd >/dev/null 2>&1 &&
		command -v od >/dev/null 2>&1 && command -v mktemp >/dev/null 2>&1
}

tty_leave() {
	trap - INT TERM 2>/dev/null || true
	if [ -n "${m_saved:-}" ]; then
		stty "$m_saved" 2>/dev/null
	fi
	if [ -n "${m_keyfile:-}" ]; then
		rm -f -- "$m_keyfile"
	fi
	m_saved=
	m_keyfile=
}

tty_abort() {
	tty_leave
	printf '\n' >&2
	exit 130
}

tty_enter() {
	m_saved=$(stty -g 2>/dev/null) || return 1
	m_keyfile=$(mktemp) || {
		stty "$m_saved" 2>/dev/null
		return 1
	}
	stty -echo -icanon min 1 time 0 2>/dev/null || {
		tty_leave
		return 1
	}
	trap tty_abort INT TERM
}

# One byte from the terminal -> m_byte (decimal), or failure at EOF.
read_byte() {
	dd bs=1 count=1 of="$m_keyfile" 2>/dev/null || true
	[ -s "$m_keyfile" ] || return 1
	m_byte=$(od -An -tu1 "$m_keyfile" | tr -d ' ')
	return 0
}

# Sets m_key: up|down|enter|digit|abort|eof|ignore, m_digit if digit.
read_key() {
	m_key=ignore
	m_digit=
	read_byte || {
		m_key=eof
		return 0
	}
	case $m_byte in
	27)
		read_byte || return 0
		case $m_byte in
		91 | 79)
			read_byte || return 0
			case $m_byte in
			65) m_key=up ;;
			66) m_key=down ;;
			esac
			;;
		esac
		;;
	13 | 10) m_key=enter ;;
	3 | 4 | 113) m_key=abort ;;
	106) m_key=down ;;
	107) m_key=up ;;
	*)
		if [ "$m_byte" -ge 49 ] && [ "$m_byte" -le 57 ]; then
			m_key=digit
			m_digit=$((m_byte - 48))
		fi
		;;
	esac
}

# Redraws the menu in place on stderr. Cursor rests at the end of the hint line.
draw_menu() {
	if [ -n "${m_drawn:-}" ]; then
		printf '\033[%dA' "$(($# + 1))" >&2
	fi
	printf '\r\033[K%s%s%s\n' "$c_bold" "$m_prompt" "$c_reset" >&2
	i=1
	for opt in "$@"; do
		printf '\r\033[K' >&2
		if [ "$i" -eq "$m_cur" ]; then
			printf '%s  ❯ ' "$c_bold" >&2
		else
			printf '    ' >&2
		fi
		printf '%-12s' "$opt" >&2
		note=$(menu_note "$opt")
		if [ -n "$note" ]; then
			printf '  %s%s%s' "$c_dim" "$note" "$c_reset" >&2
		fi
		if [ "$i" -eq "$m_cur" ]; then
			printf '%s' "$c_reset" >&2
		fi
		printf '\n' >&2
		i=$((i + 1))
	done
	printf '\r\033[K' >&2
	printf '%s↑↓/jk move · enter select · digit picks · q quits%s' "$c_dim" "$c_reset" >&2
	m_drawn=1
}

nth_opt() {
	i=1
	for opt in "$@"; do
		if [ "$i" -eq "$m_cur" ]; then
			printf '%s\n' "$opt"
			return 0
		fi
		i=$((i + 1))
	done
}

# choose_raw PROMPT OPTION...: single select; prints the chosen option.
choose_raw() {
	m_prompt=$1
	shift
	m_cur=1
	m_drawn=
	tty_enter || return 1
	result=
	while :; do
		draw_menu "$@"
		read_key
		case $m_key in
		eof)
			tty_leave
			printf '\n' >&2
			die "no input"
			;;
		abort)
			tty_leave
			printf '\n' >&2
			exit 130
			;;
		up)
			if [ "$m_cur" -gt 1 ]; then
				m_cur=$((m_cur - 1))
			else
				m_cur=$#
			fi
			;;
		down)
			if [ "$m_cur" -lt "$#" ]; then
				m_cur=$((m_cur + 1))
			else
				m_cur=1
			fi
			;;
		digit)
			if [ "$m_digit" -ge 1 ] && [ "$m_digit" -le "$#" ]; then
				m_cur=$m_digit
				result=$(nth_opt "$@")
				break
			fi
			;;
		enter)
			result=$(nth_opt "$@")
			break
			;;
		esac
	done
	draw_menu "$@"
	tty_leave
	printf '\n' >&2
	printf '%s\n' "$result"
}

# choose_numbered PROMPT OPTION...: prints the chosen option on stdout; menu goes to stderr.
choose_numbered() {
	prompt=$1
	shift
	i=1
	for opt in "$@"; do
		note=$(menu_note "$opt")
		printf '  %2d) %-12s' "$i" "$opt" >&2
		if [ -n "$note" ]; then
			printf ' %s%s%s' "$c_dim" "$note" "$c_reset" >&2
		fi
		printf '\n' >&2
		i=$((i + 1))
	done
	while :; do
		printf '%s%s%s [%s1-%d%s]: ' "$c_bold" "$prompt" "$c_reset" "$c_dim" "$#" "$c_reset" >&2
		IFS= read -r ans || die "no input"
		case $ans in
		'' | *[!0-9]*)
			printf '%senter a number 1-%d%s\n' "$c_dim" "$#" "$c_reset" >&2
			continue
			;;
		esac
		i=1
		for opt in "$@"; do
			if [ "$i" -eq "$ans" ]; then
				printf '%s\n' "$opt"
				return 0
			fi
			i=$((i + 1))
		done
	done
}

# choose PROMPT OPTION...: arrow-key menu on a TTY, numbered prompt otherwise.
choose() {
	if menu_raw_ok; then
		choose_raw "$@" && return 0
	fi
	choose_numbered "$@"
}

# preflight: checks every build tool before any build starts.
preflight() {
	missing=
	found=
	for tool in cargo "${CC:-cc}"; do
		if command -v "$tool" >/dev/null 2>&1; then
			found="$found $tool"
		else
			missing="$missing
  $tool ✗"
		fi
	done
	if [ -n "$missing" ]; then
		die "missing build tools; install them and retry:$missing"
	fi
	ok "build tools found:$found"
}

do_install() {
	preflight
	inst=$(installed_version)
	if [ -n "$inst" ]; then
		warn "replacing already-installed go-teams ($inst) in $bindir"
	fi
	printf '  building %s (%s) ...\n' "$name" "$repo_version"
	# Build output goes to a log shown only on failure.
	log=$(mktemp)
	trap 'rm -f -- "$log"' EXIT INT TERM
	if ! (cd "$repo" && cargo build --release) >"$log" 2>&1; then
		cat "$log" >&2
		die "build failed (see above) — nothing was installed"
	fi
	rm -f "$log"
	trap - EXIT INT TERM

	mkdir -p "$bindir"
	install -m 0755 "$repo/target/release/$name" "$bindir/$name.tmp.$$"
	mv -f "$bindir/$name.tmp.$$" "$bindir/$name"
	ok "installed $bindir/$name ($repo_version)"

	# App icon + desktop entry: the icon shows in notifications and makes
	# the installed binary recognisable to the desktop environment.
	mkdir -p "$icondir" "$pngdir" "$appdir"
	install -m 0644 "$repo/assets/$name.svg" "$icondir/$name.svg"
	install -m 0644 "$repo/assets/$name.png" "$pngdir/$name.png"
	install -m 0644 "$repo/assets/$name.desktop" "$appdir/$name.desktop"
	if command -v gtk-update-icon-cache >/dev/null 2>&1; then
		gtk-update-icon-cache -q -t "$PREFIX/share/icons/hicolor" 2>/dev/null || true
	fi
	ok "installed icon $icondir/$name.svg and $appdir/$name.desktop"

	case ":$PATH:" in
	*":$bindir:"*)
		ok "ready: run '$name' (snapshot: $name -print)"
		;;
	*) warn "$bindir is not on PATH; add it to your shell profile, then run '$name'" ;;
	esac
}

do_uninstall() {
	inst=$(installed_version)
	removed=
	if [ -e "$bindir/$name" ]; then
		rm -f -- "$bindir/$name"
		if [ -n "$inst" ]; then
			ok "removed $bindir/$name (was $inst)"
		else
			ok "removed $bindir/$name"
		fi
		removed=1
	fi
	if [ -e "$icondir/$name.svg" ]; then
		rm -f -- "$icondir/$name.svg"
		ok "removed $icondir/$name.svg"
		removed=1
	fi
	if [ -e "$pngdir/$name.png" ]; then
		rm -f -- "$pngdir/$name.png"
		ok "removed $pngdir/$name.png"
		removed=1
	fi
	if [ -e "$appdir/$name.desktop" ]; then
		rm -f -- "$appdir/$name.desktop"
		ok "removed $appdir/$name.desktop"
		removed=1
	fi
	if [ -z "$removed" ]; then
		ok "$name is not installed; nothing to do"
	fi
}

action=
for a in "$@"; do
	case $a in
	install | uninstall) action=$a ;;
	-h | --help | help)
		usage
		exit 0
		;;
	*)
		usage >&2
		die "unknown argument: $a"
		;;
	esac
done

header

if [ -z "$action" ]; then
	[ -t 0 ] || die "no action given; use install or uninstall"
	action=$(choose "Action" install uninstall)
fi

case $action in
install) do_install ;;
uninstall) do_uninstall ;;
esac
