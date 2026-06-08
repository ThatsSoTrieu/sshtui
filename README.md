# sshtui

A focused terminal UI for connecting to your SSH hosts and managing your SSH
keys. Inspired by [servonaut](https://pypi.org/project/servonaut/), but trimmed
to the essentials: no cloud APIs, no SCP, no log tailing — just hosts and keys.

`~/.ssh/config` is the source of truth. sshtui reads it, edits it in place
(preserving your comments and layout, with a `config.bak` backup on every
write), and connects with plain `ssh <alias>` — so everything keeps working
outside the tool too.

## Features

- **Hosts** — browse hosts from `~/.ssh/config`, fuzzy-filter, connect, and
  add / edit / delete host blocks through a form. Recently-used and favourited
  hosts float to the top.
- **Keys** — list keypairs in `~/.ssh` with type, fingerprint, agent status and
  which hosts use them; generate new keys, delete them, copy a key to a server
  (`ssh-copy-id`), and add/remove keys from `ssh-agent`.

## Install

```sh
make install      # cargo install into ~/.cargo/bin
make local        # build release + symlink into ~/.local/bin
make static       # fully static musl binary (needs the musl target)
```

`make` (or `cargo build --release`) on its own just builds the binary at
`target/release/sshtui`.

## Usage

```sh
sshtui            # launch the TUI
sshtui --help
sshtui --version
```

### Keybindings

| Context | Key | Action |
|---|---|---|
| Hosts | `Enter` | connect (`ssh <alias>`) |
| Hosts | `a` / `e` / `d` | add / edit / delete host |
| Host form | `Ctrl+K` | pick IdentityFile from your keys |
| Hosts | `c` | copy a key to this host |
| Hosts | `f` | toggle favourite |
| Hosts | `/` | fuzzy filter |
| Keys | `g` | generate a key |
| Keys | `d` | delete keypair |
| Keys | `c` | copy this key to a host |
| Keys | `Space` | add/remove key in ssh-agent |
| Global | `Tab` | switch Hosts ⇄ Keys |
| Global | `r` | reload |
| Global | `?` | help |
| Global | `q` | quit |

Connecting, `ssh-copy-id`, key generation and `ssh-add` temporarily suspend the
TUI and hand the terminal to the real command (so passphrase/password prompts
work), then return.

## Environment

| Variable | Default | Purpose |
|---|---|---|
| `SSHTUI_CONFIG` | `~/.ssh/config` | ssh config to read/edit |
| `SSHTUI_STATE` | `~/.config/sshtui/state.toml` | last-used / favourites metadata |

Point `SSHTUI_CONFIG` at a throwaway file to experiment without touching your
real config.

## Safety

- `~/.ssh/config` is backed up to `config.bak` before every write and written
  with mode `0600`.
- Deleting a host or key requires confirmation.
- Passphrases are never read or stored by sshtui — the native `ssh`,
  `ssh-keygen` and `ssh-add` prompts handle them.
