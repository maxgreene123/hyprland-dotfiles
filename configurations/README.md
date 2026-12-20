# Configurations

Settings for the apps and tools I use on this desktop, apart from the session itself.

| Folder | Installs to | What it is |
| --- | --- | --- |
| `nvim/` | `~/.config/nvim/` | Neovim. See below. |
| `onedrive/` | `~/.config/onedrive/config` | The OneDrive client. It syncs to `~/Documents/Onedrive-UGA`, including shared business items, and runs as `onedrive.service`. |
| `alacritty/` | `~/.config/alacritty/alacritty.toml` | The terminal: JetBrains Mono Nerd Font at 12 pt, 80% opacity, frosted by Hyprland's blur. Shift+Enter sends Esc and Enter. |
| `zsh/` | `~/.zshrc` | The shell: Oh My Zsh with the robbyrussell theme and the git plugin, plus autosuggestions and syntax highlighting. `~/.local/bin` comes first in `PATH`. |

## Neovim

The config comes from [osx-dotfiles](https://github.com/maxgreene123/osx-dotfiles/tree/main/nvim). This copy drops Copilot and adds language servers.

- **Plugins:** lazy.nvim pins them in `lazy-lock.json`, and the first launch installs them.
  - nvim-lspconfig, nvim-cmp with LuaSnip, and Treesitter for highlighting
  - fzf-lua for search
  - nvim-tree as the file tree
- **Language servers** (from `install/packages.txt`):
  - C/C++: clangd
  - Rust: rust-analyzer
  - Java: jdtls
  - Python: pyright
  - TypeScript and JavaScript: ts_ls
  - Lua: lua_ls
  - LaTeX: texlab
  - shell: bashls
  - QML: qmlls
  - JSON, YAML, TOML, HTML, CSS, and Markdown
- **TypeScript fallback:** ts_ls falls back to the TypeScript under Neovim's data folder. The installer links that path to the `typescript` package.
- **Keys:** Space is the leader.
  - `<leader>ff` finds files, `<leader>fg` greps, `<leader>fb` lists buffers, and `<leader>fh` searches help.
  - `<leader>e` toggles the file tree.
  - `:KB` searches every keybinding.
