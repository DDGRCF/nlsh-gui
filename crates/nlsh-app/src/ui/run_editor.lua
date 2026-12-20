-- Loaded only in the isolated launch.json / tasks.json editor.
local api, fn = vim.api, vim.fn
local root = fn.getcwd()
local vars = {
  workspaceFolder = root, workspaceRoot = root, cwd = root,
  workspaceFolderBasename = fn.fnamemodify(root, ':t'),
  userHome = vim.env.HOME, pathSeparator = '/', ['/'] = '/',
}
vim.g.vim_json_warnings = 0
vim.cmd('syntax on')
vim.opt_local.filetype = 'jsonc'
vim.cmd('silent! syntax clear jsonTrailingCommaError')
vim.cmd([[syntax match LaunchVariable /\${[^}]*}/ containedin=jsonString,jsonStringMatch]])
vim.api.nvim_set_hl(0, 'LaunchVariable', {fg='#92B5FA'})
vim.api.nvim_set_hl(0, 'jsonKeyword', {fg='#B8BCF7'})
vim.api.nvim_set_hl(0, 'jsonString', {fg='#92D9C0'})
vim.opt_local.number = true
vim.opt_local.autoindent = true
vim.opt_local.expandtab = true
vim.opt_local.shiftwidth = 2
vim.opt.completeopt = 'menuone,noselect,noinsert'
vim.opt.pumheight = 8
vim.opt.showmode = false
vim.opt.laststatus = 2
vim.opt.statusline = '  %t %m %= Tab 选择   Enter 确认   Ctrl-S 保存    %l:%c  '
vim.opt.termguicolors = true
vim.api.nvim_set_hl(0, 'Pmenu', {fg='#CBD5E1',bg='#1E2330'})
vim.api.nvim_set_hl(0, 'PmenuSel', {fg='#E5E9F0',bg='#344773'})
vim.api.nvim_set_hl(0, 'PmenuKind', {fg='#62DDB1',bg='#1E2330'})

local function variable(key)
  if key:sub(1,4) == 'env:' then return vim.env[key:sub(5)] end
  return vars[key]
end

-- Return the raw JSON string prefix at the cursor, excluding quotes and comments.
local function prefix(line)
  local start, i = nil, 1
  while i <= #line do
    local ch = line:sub(i,i)
    if ch == '"' then
      if start then start = nil else start = i+1 end
    elseif start and ch == '\\' then i = i+1
    elseif not start and line:sub(i,i+1) == '//' then return end
    i = i+1
  end
  if start then return line:sub(start) end
end

local function suggestions(raw)
  local matches = {}
  local partial = raw:match('(%${[%w_:/]*)$') or raw:match('(%$)$')
  if partial and not partial:find('/') then
    local function add(k)
      local key = '${' .. k .. '}'
      if vim.startswith(key, partial) then
        table.insert(matches, {word=key, kind='变量'})
      end
    end
    for k in pairs(vars) do add(k) end
    if vim.startswith(partial, '${env:') then
      for k in pairs(fn.environ()) do add('env:'..k) end
    elseif vim.startswith('${env:',partial) then
      table.insert(matches, {word='${env:', kind='环境'})
    end
    table.sort(matches, function(a,b)
      if a.word == b.word then return false end
      if a.word == '${workspaceFolder}' then return true end
      if b.word == '${workspaceFolder}' then return false end
      return #a.word < #b.word or (#a.word==#b.word and a.word < b.word)
    end)
    return #partial, matches
  end
  local base, tail = raw:match('^(.*[/])([^/]*)$')
  if not base then return end
  local ok, path = pcall(vim.json.decode, '"'..base..'"')
  if not ok then return end
  local missing = false
  path = path:gsub('%${([^}]+)}', function(k)
    local v = variable(k)
    if not v then missing = true end
    return v
  end)
  if missing or path:find('%z') then return end
  if path:sub(1,1) ~= '/' then path = root..'/'..path end
  local scan = (vim.uv or vim.loop).fs_scandir(path)
  if not scan then return end
  for _ = 1, 8192 do
    local name, ty = (vim.uv or vim.loop).fs_scandir_next(scan)
    if not name then break end
    if (name:sub(1,1) ~= '.' or tail:sub(1,1) == '.') and not name:find('%c') then
      local escaped = vim.json.encode(name):sub(2,-2)
      if vim.startswith(escaped,tail) then
        local dir = ty == 'directory' or ((not ty or ty=='link') and fn.isdirectory(path..name)==1)
        table.insert(matches,{word=escaped..(dir and '/' or ''),kind=dir and '目录' or '文件'})
      end
    end
  end
  table.sort(matches,function(a,b)
    if a.kind ~= b.kind then return a.kind=='目录' end
    return a.word < b.word
  end)
  while #matches > 160 do table.remove(matches) end
  if #matches==1 and matches[1].word==tail then return end
  return #tail,matches
end

local function complete()
  if fn.mode() ~= 'i' or fn.pumvisible()==1 then return end
  local col = fn.col('.')-1
  local line = api.nvim_get_current_line():sub(1,col)
  local raw = prefix(line)
  if not raw then return end
  local n, matches = suggestions(raw)
  if matches and line:sub(1,#line-#raw):match('"cwd"%s*:%s*"$') then
    matches = vim.tbl_filter(function(v) return v.kind ~= '文件' end, matches)
  end
  if matches and #matches > 0 then fn.complete(col-n+1, matches) end
end
api.nvim_create_autocmd('TextChangedI',{buffer=0, callback=complete})
api.nvim_create_autocmd('CompleteDone',{buffer=0,callback=function()
  local item = vim.v.completed_item
  if item and item.word and (item.word:sub(-1)=='/' or item.word=='${env:') then
    vim.schedule(complete)
  end
end})
for key, action in pairs({['<Tab>']='<C-n>', ['<S-Tab>']='<C-p>', ['<CR>']='<C-y>', ['<Esc>']='<C-e>'}) do
  vim.keymap.set('i',key,function()
    if fn.pumvisible()==0 then return key end
    if key=='<CR>' and fn.complete_info().selected==-1 then return '<C-n><C-y>' end
    return action
  end,{expr=true,buffer=true})
end
vim.keymap.set({'i','n'},'<C-s>','<Cmd>update<CR>',{buffer=true})
