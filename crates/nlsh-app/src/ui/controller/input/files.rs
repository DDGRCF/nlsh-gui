use crate::ui::controller::*;

impl CockpitApp {
    pub(in crate::ui::controller) fn file_action(&mut self,kind:file_ops::Kind){
        let e=&mut self.ui.explorer;
        let data=&self.ui.shell_sidebar;
        let paths=e.targets(data);
        if paths.is_empty(){return;}
        e.space_down=false;
        let d=file_ops::Dialog::new(kind,PathBuf::from(&data.cwd),paths.clone());
        let id=d.id;
        e.dialog=Some(d);
        let tx=self.async_tx.clone();
        let wake=self.wake_cb.clone();
        std::thread::spawn(move||{
            let _=tx.send(AsyncResult::FilePreview(id,file_ops::inspect(paths)));
            wake();
        });
    }

    pub(in crate::ui::controller) fn confirm_file_action(&mut self,confirm:bool){
        let Some(d)=&mut self.ui.explorer.dialog else{return;};
        if d.busy{return;}
        if !confirm || d.kind==file_ops::Kind::Info {
            self.ui.explorer.dialog=None;
            return;
        }
        if !d.ready(){return;}
        let targets=match d.plan(){Ok(t)=>t,Err(err)=>{d.message=err.to_string();return;}};
        let job=d.clone();
        d.busy=true;
        d.message.clear();
        let tx=self.async_tx.clone();
        let wake=self.wake_cb.clone();
        std::thread::spawn(move||{
            let _=tx.send(AsyncResult::FileDone(job.id,job.execute(targets)));
            wake();
        });
    }

    pub(in crate::ui::controller) fn file_dialog_key(&mut self,key:&Key,repeat:bool){
        let Some(d)=&mut self.ui.explorer.dialog else{return;};
        if d.busy{return;}
        let edit=d.kind==file_ops::Kind::Rename;
        match key{
            Key::Named(NamedKey::Escape) if !repeat=>self.confirm_file_action(false),
            Key::Named(NamedKey::Enter) if !repeat && (d.kind!=file_ops::Kind::Trash || self.mods==ModifiersState::CONTROL)=>self.confirm_file_action(true),
            Key::Named(NamedKey::ArrowDown)=>d.step(1),
            Key::Named(NamedKey::ArrowUp)=>d.step(-1),
            Key::Named(NamedKey::PageDown)=>d.step(5),
            Key::Named(NamedKey::PageUp)=>d.step(-5),
            Key::Character(c) if !edit && c=="j"=>d.step(1),
            Key::Character(c) if !edit && c=="k"=>d.step(-1),
            Key::Character(c) if edit && self.mods.control_key() && c=="a"=>d.replace=true,
            Key::Character(c) if edit && self.mods.control_key() && c=="v"=>d.input(&clipboard_paste().unwrap_or_default()),
            Key::Named(NamedKey::Backspace) if edit=>{
                if d.replace{d.text.clear();d.replace=false;}else{d.text.pop();}
                if !d.items.is_empty(){d.message.clear();}
            }
            Key::Named(NamedKey::Space) if edit=>d.input(" "),
            Key::Character(c) if edit && !self.mods.control_key() && !self.mods.alt_key()=>d.input(c),
            _=>{}
        }
    }

    pub(in crate::ui::controller) fn pick_sidebar_row(&mut self,path:&Path) {
        let e=&mut self.ui.explorer;
        let data=&self.ui.shell_sidebar;
        if !e.active {e.open(data,self.ui.sidebar_scroll);}
        if let Some(i)=e.rows.iter().position(|&i|data.entries[i].full_path==path){
            e.cursor=i;
            e.step(0,data);
        }
    }

    pub(in crate::ui::controller) fn browse_directory(&mut self, path: PathBuf) {
        self.ui.explorer.browse(path, &self.ui.shell_sidebar.cwd);
        self.refresh_sidebar_if_needed(true);
    }

    pub(in crate::ui::controller) fn select_file(&mut self, path: PathBuf, insert: bool) {
        self.ui.explorer.close();
        self.ui.explorer.selected = Some(path.clone());
        if self.ui.shell_sidebar.git.as_ref().and_then(|g| g.marks.get(&path)) == Some(&'D') {
            self.open_git();
            if let (Some(p), Some(g)) = (&mut self.ui.git_picker, &self.ui.shell_sidebar.git) {
                if let Some(i) = g.rows.iter().position(|r| g.root.join(&r.path) == path) {
                    p.selected = i;
                }
            }
            return;
        }
        if !insert {
            let tx = self.async_tx.clone();
            let wake = self.wake_cb.clone();
            std::thread::spawn(move || {
                if let Err(e) = crate::ui::sidebar::explorer::open_default(&path) {
                    let _ = tx.send(AsyncResult::OpenError(format!("打开文件失败 · {e}")));
                    wake();
                }
            });
            return;
        }
        if !self.model_enabled(){
            self.copy_text(path.to_string_lossy().into_owned());
            return;
        }
        let ins = format!("{} ", shell_quote(&path.to_string_lossy()));
        let cur = self.ui.dock_cursor_byte.min(self.ui.dock_text.len());
        self.ui.dock_text.insert_str(cur, &ins);
        self.ui.dock_cursor_byte = cur + ins.len();
        self.ui.focus_target = FocusTarget::CommandDock;
        self.refresh_live_route_hint();
    }

    pub(in crate::ui::controller) fn explorer_key(&mut self, key: &Key, alt: bool, ctrl: bool, repeat: bool) -> bool {
        let ch = match key {
            Key::Character(c) => c.as_str(),
            _ => "",
        };
        if alt && ch.eq_ignore_ascii_case("e") {
            if repeat { return true; }
            if self.ui.explorer.active {
                self.ui.explorer.close();
            } else {
                self.ui.notices.open = false;
                self.ui.picker = None;
                self.ui.git_picker = None;
                self.ui.help_overlay_open = false;
                self.ui.agent_menu_open = false;
                self.ui.ime_preedit = None;
                self.ui.explorer.open(&self.ui.shell_sidebar, self.ui.sidebar_scroll);
            }
            return true;
        }
        if !self.ui.explorer.active { return false; }
        if alt && !ctrl && ch.len() == 1 && "hjkl123456789".contains(ch) {
            if let Ok(n) = ch.parse::<u32>() {
                if self.layout.contains(PaneId(n)) {
                    self.choose_pane(PaneId(n));
                }
            } else {
                self.ui.explorer.close();
                self.pane_direction_key(key, repeat);
                // At a layout edge the current pane still needs keyboard focus.
                self.activate_terminal();
            }
            return true;
        }
        if alt && (matches!(key, Key::Named(NamedKey::Space)) || matches!(ch.to_ascii_lowercase().as_str(), "g" | "p" | "n" | "b" | " ")) {
            self.ui.explorer.close();
            return false;
        }
        let data = &self.ui.shell_sidebar;
        let e = &mut self.ui.explorer;
        let searching = e.query.is_some();
        let pending = e.directory.as_deref().is_some_and(|dir| dir != data.cwd);
        match key {
            Key::Named(NamedKey::Escape) if repeat=>{},
            Key::Named(NamedKey::Escape) if !e.marked.is_empty() => {
                e.marked.clear();e.space_down=false;
            }
            Key::Named(NamedKey::Escape) if searching => {
                e.query = None;
                e.refresh(data);
            }
            Key::Named(NamedKey::Escape) => e.close(),
            _ if pending => {}
            _ if !searching && (matches!(key,Key::Named(NamedKey::Space)) || ch==" ")=>{
                if !repeat {e.space();}
            }
            _ if !searching && e.space_down && matches!(ch,"j"|"k"|"h"|"l")=>{
                e.extend(if matches!(ch,"j"|"l"){1}else{-1},data);
            }
            _ if ctrl && ch=="a" && !repeat=>{
                e.marked=e.rows.iter().map(|i|data.entries[*i].full_path.clone()).collect();
                if searching && !e.marked.is_empty(){ e.query=None; e.refresh(data); }
            }
            _ if !searching && !repeat && ch=="i"=>self.file_action(file_ops::Kind::Info),
            _ if !searching && !repeat && (ch=="r" || matches!(key,Key::Named(NamedKey::F2)))=>self.file_action(file_ops::Kind::Rename),
            _ if !searching && !repeat && (ch=="d" || matches!(key,Key::Named(NamedKey::Delete)))=>self.file_action(file_ops::Kind::Trash),
            Key::Named(NamedKey::Tab) if !searching && !repeat=>{
                if let Some(row)=e.entry(data).filter(|r|r.is_dir){
                    e.toggle_branch(row.full_path.clone());
                    self.refresh_sidebar_if_needed(true);
                }
            }
            Key::Named(NamedKey::ArrowDown) => e.step(1, data),
            Key::Named(NamedKey::ArrowUp) => e.step(-1, data),
            Key::Named(NamedKey::Home) => e.step(isize::MIN, data),
            Key::Named(NamedKey::End) => e.step(isize::MAX, data),
            Key::Named(NamedKey::PageDown) => e.step(10, data),
            Key::Named(NamedKey::PageUp) => e.step(-10, data),
            _ if ctrl && ch.eq_ignore_ascii_case("n") => e.step(1, data),
            _ if ctrl && ch.eq_ignore_ascii_case("p") => e.step(-1, data),
            _ if !searching && ch == "j" => e.step(1, data),
            _ if !searching && ch == "k" => e.step(-1, data),
            _ if !searching && !repeat && ch == "." && !ctrl && !alt => {
                e.hide_dotfiles = !e.hide_dotfiles;
                e.marked.clear();
                e.space_down=false;
                self.ui.sidebar_scroll=0;
                self.refresh_sidebar_if_needed(true);
            }
            _ if !searching && ch == "/" && e.marked.is_empty() => e.search("", data),
            _ if !searching && ch.eq_ignore_ascii_case("y") && !repeat => {
                let paths=e.targets(data);
                if !paths.is_empty(){
                    self.copy_text(paths.iter().map(|p|p.to_string_lossy()).collect::<Vec<_>>().join("\n"));
                }
            }
            _ if !searching && !repeat && !ctrl && !alt && ch == "0" => {
                if e.return_to_origin(&data.cwd) {
                    self.refresh_sidebar_if_needed(true);
                }
            }
            _ if !searching && (ch == "h" || matches!(key, Key::Named(NamedKey::ArrowLeft | NamedKey::Backspace))) => {
                if let Some(parent) = Path::new(&data.cwd).parent() {
                    self.browse_directory(parent.to_owned());
                }
            }
            _ if !searching && !repeat && (ch=="L" || (ch=="l" && self.mods.shift_key()))=>{
                if let Some(row)=e.entry(data).filter(|r|r.is_dir) {
                    self.browse_directory(row.full_path.clone());
                }
            }
            _ if !searching && !repeat && (ch=="l" || matches!(key,Key::Named(NamedKey::ArrowRight)))=>{
                if e.expand_or_descend(data){self.refresh_sidebar_if_needed(true);}
            }
            Key::Named(NamedKey::Enter) if !repeat=>{
                if let Some(entry)=e.entry(data) {
                    let path=entry.full_path.clone();
                    if entry.is_dir {
                        if searching {e.query=None;e.refresh(data);}
                        e.toggle_branch(path);
                        self.refresh_sidebar_if_needed(true);
                    }else{
                        self.select_file(path,ctrl);
                    }
                }
            }
            Key::Named(NamedKey::Backspace) if searching => {
                if let Some(query) = e.query.as_mut() { query.pop(); }
                e.refresh(data);
            }
            Key::Named(NamedKey::Space) if searching => e.search(" ", data),
            Key::Character(c) if searching && !alt && !ctrl => e.search(c, data),
            _ => {}
        }
        true
    }
}
