# Configurations

App and tool settings outside the session.

| Folder | Installs to | What |
| --- | --- | --- |
| `nvim/` | `~/.config/nvim/` | Neovim. See below. |
| `onedrive/` | `~/.config/onedrive/config` | OneDrive client. Syncs `~/Documents/Onedrive-UGA`, shared business items included. Runs as `onedrive.service`. |
| `alacritty/` | `~/.config/alacritty/alacritty.toml` | Terminal: JetBrainsMono Nerd Font 12 pt, 80% opacity, frosted by Hyprland's blur. Shift+Enter sends Esc then Enter. |
| `zsh/` | `~/.zshrc` | Oh My Zsh (robbyrussell theme, git plugin), autosuggestions, syntax highlighting. `PATH` starts with `~/.local/bin`, then `~/.local/share/pnpm/bin`. |

## Neovim

From [osx-dotfiles](https://github.com/maxgreene123/osx-dotfiles/tree/main/nvim), minus Copilot, plus language servers.

- **Plugins:** lazy.nvim pins them in `lazy-lock.json`; first launch installs them.
  - nvim-lspconfig, nvim-cmp with LuaSnip, Treesitter highlighting
  - fzf-lua: search
  - nvim-tree: file tree
- **Language servers** (packages in `install/packages.txt`):
  - C/C++: clangd
  - Rust: rust_analyzer
  - Java: jdtls
  - Python: pyright
  - TypeScript, JavaScript: ts_ls
  - Lua: lua_ls
  - LaTeX: texlab
  - Shell: bashls
  - QML: qmlls, from `/usr/lib/qt6/bin/qmlls`
  - JSON: jsonls; YAML: yamlls; TOML: taplo; HTML: html; CSS: cssls; Markdown: marksman
- **TypeScript fallback:** ts_ls falls back to `typescript-runtime/` in Neovim's data folder. Installer links it to `/usr/lib/node_modules/typescript`.
- **Keys:** leader is Space.
  - `<leader>ff` files, `<leader>fg` grep, `<leader>fb` buffers, `<leader>fh` help.
  - `<leader>e` toggles file tree.
  - `:KB` (or `:kb`) searches every keybinding.
