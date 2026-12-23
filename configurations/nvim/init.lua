-- leader must be first
vim.g.mapleader = " "
vim.g.maplocalleader = " "

-- Use nvim-tree instead of netrw.
vim.g.loaded_netrw = 1
vim.g.loaded_netrwPlugin = 1

-- ================= General opts =================
vim.o.number = true
vim.o.relativenumber = true
vim.o.termguicolors = true

-- Bootstrap lazy.nvim on a fresh installation.
local lazypath = vim.fn.stdpath("data") .. "/lazy/lazy.nvim"
if not vim.uv.fs_stat(lazypath) then
    local output = vim.fn.system({
        "git", "clone", "--filter=blob:none", "--branch=stable",
        "https://github.com/folke/lazy.nvim.git", lazypath,
    })
    if vim.v.shell_error ~= 0 then
        error("Failed to install lazy.nvim:\n" .. output)
    end
end
vim.opt.rtp:prepend(lazypath)

-- ================= Plugins =================
require("lazy").setup({
    -- LSP: loads when a file is opened, with cmp-nvim-lsp for completion capabilities.
    {
        "neovim/nvim-lspconfig",
        event = { "BufReadPre", "BufNewFile" },
        dependencies = { "hrsh7th/cmp-nvim-lsp" },
        config = function()
            vim.lsp.config("*", { capabilities = require("cmp_nvim_lsp").default_capabilities() })
            vim.lsp.config("ts_ls", {
                init_options = {
                    tsserver = {
                        fallbackPath = vim.fn.stdpath("data") .. "/typescript-runtime/node_modules/typescript/lib/tsserver.js",
                    },
                },
                root_dir = function(bufnr, on_dir)
                    local root = vim.fs.root(bufnr, {
                        { "package-lock.json", "yarn.lock", "pnpm-lock.yaml", "bun.lockb", "bun.lock" },
                        "tsconfig.json", "jsconfig.json", "package.json", ".git",
                    })
                    on_dir(root or vim.fs.dirname(vim.api.nvim_buf_get_name(bufnr)))
                end,
            })
            -- Arch keeps qmlls out of PATH.
            vim.lsp.config("qmlls", { cmd = { "/usr/lib/qt6/bin/qmlls" } })
            vim.lsp.enable({
                "pyright", "ts_ls", "lua_ls", "texlab",
                "clangd", "rust_analyzer", "jdtls", "bashls", "qmlls",
                "jsonls", "yamlls", "taplo", "html", "cssls", "marksman",
            })
        end,
    },

    -- Treesitter (master branch does not support lazy-loading)
    {
        "nvim-treesitter/nvim-treesitter",
        branch = "master",
        lazy = false,
        build = ":TSUpdate",
        -- The master branch asks for one node per capture (`all = false`).
        -- Neovim 0.13 ignores that and passes lists, and its directives fail
        -- on code in Markdown, HTML and heredocs.
        init = function()
            for _, add in ipairs({ "add_directive", "add_predicate" }) do
                local original = vim.treesitter.query[add]
                vim.treesitter.query[add] = function(name, handler, opts)
                    if type(opts) ~= "table" or opts.all ~= false then
                        return original(name, handler, opts)
                    end
                    return original(name, function(match, ...)
                        local nodes = {}
                        for id, list in pairs(match) do
                            nodes[id] = type(list) == "table" and list[#list] or list
                        end
                        return handler(nodes, ...)
                    end, opts)
                end
            end
        end,
        main = "nvim-treesitter.configs",
        opts = {
            ensure_installed = {
                "lua", "python", "javascript", "java", "c", "cpp", "rust", "bash",
                "typescript", "tsx", "json", "yaml", "toml", "html", "css",
                "markdown", "markdown_inline", "qmljs",
            },
            highlight = { enable = true },
        },
    },

    -- Fuzzy search
    {
        "ibhagwan/fzf-lua",
        dependencies = { "nvim-tree/nvim-web-devicons" },
        cmd = "FzfLua",
        keys = {
            { "<leader>ff", function() require("fzf-lua").files() end,     desc = "Find files" },
            { "<leader>fg", function() require("fzf-lua").live_grep() end, desc = "Live grep" },
            { "<leader>fb", function() require("fzf-lua").buffers() end,   desc = "Buffers" },
            { "<leader>fh", function() require("fzf-lua").helptags() end,  desc = "Help tags" },
        },
        opts = {},
    },

    -- Autocomplete: loads on first insert or command-line use
    {
        "hrsh7th/nvim-cmp",
        event = { "InsertEnter", "CmdlineEnter" },
        dependencies = {
            "hrsh7th/cmp-nvim-lsp",
            "hrsh7th/cmp-buffer",
            "hrsh7th/cmp-path",
            "hrsh7th/cmp-cmdline",
            "L3MON4D3/LuaSnip",
        },
        config = function()
            local cmp = require("cmp")
            cmp.setup({
                snippet = { expand = function(args) require("luasnip").lsp_expand(args.body) end },
                mapping = cmp.mapping.preset.insert({
                    ["<C-Space>"] = cmp.mapping.complete(),
                    ["<CR>"]      = cmp.mapping.confirm({ select = true }),
                }),
                sources = cmp.config.sources({
                    { name = "nvim_lsp" },
                    { name = "buffer" },
                    { name = "path" },
                }),
            })
            cmp.setup.cmdline(":", {
                mapping = cmp.mapping.preset.cmdline(),
                sources = cmp.config.sources({ { name = "path" } }, { { name = "cmdline" } }),
            })
            cmp.setup.cmdline({ "/", "?" }, {
                mapping = cmp.mapping.preset.cmdline(),
                sources = { { name = "buffer" } },
            })
        end,
    },

    -- File tree (not lazy, so `nvim <dir>` opens the tree)
    {
        "nvim-tree/nvim-tree.lua",
        dependencies = { "nvim-tree/nvim-web-devicons" },
        -- netrw is already disabled above; hijacking it again raises E216
        opts = { hijack_netrw = false },
        keys = {
            { "<leader>e", "<cmd>NvimTreeToggle<cr>", silent = true, desc = "File tree" },
        },
        lazy = false,
    },
})

-- Search keybindings with :KB or the lowercase :kb alias.
vim.api.nvim_create_user_command("KB", function()
    require("fzf-lua").keymaps()
end, { desc = "Search Neovim keybindings" })
vim.cmd([[cnoreabbrev <expr> kb getcmdtype() == ':' && getcmdline() == 'kb' && getcmdpos() == 3 ? 'KB' : 'kb']])
