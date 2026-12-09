check() { test -f "$HOME/setup-ran"; }

apply() {
  command -v tmux
  touch "$HOME/setup-ran"
}
