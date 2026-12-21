use crate::ui::controller::*;

impl CockpitApp {
    pub(in crate::ui::controller) fn resolve_pane_ref(&self, s: &str) -> PaneId {
        if s == "cur" {
            self.layout.focused
        } else {
            PaneId::parse(s)
                .filter(|id| self.panes.contains_key(id))
                .unwrap_or(self.layout.focused)
        }
    }

    pub(in crate::ui::controller) fn refresh_live_route_hint(&mut self) {
        let text = self.ui.dock_text.trim();
        if text.is_empty() {
            self.ui.live_route_hint = None;
            return;
        }
        if matches!(self.ui.input_mode, InputMode::ForceBash) {
            self.ui.live_route_hint = Some(LiveRouteHint::Bash);
            return;
        }
        if matches!(self.ui.input_mode, InputMode::ForceNl) {
            self.ui.live_route_hint = Some(if looks_like_spawn_hint(text) {
                LiveRouteHint::Spawn
            } else {
                LiveRouteHint::Nl
            });
            return;
        }
        match classify_input(text, self.ui.input_mode, &self.aliases) {
            DispatchDecision::Empty => self.ui.live_route_hint = None,
            DispatchDecision::NativePass { .. } => {
                self.ui.live_route_hint = Some(LiveRouteHint::Bash);
            }
            DispatchDecision::NlRoute { text: t } => {
                self.ui.live_route_hint = Some(if looks_like_spawn_hint(&t) {
                    LiveRouteHint::Spawn
                } else {
                    LiveRouteHint::Nl
                });
            }
        }
    }

    pub(in crate::ui::controller) fn submit_dock_input(&mut self) {
        let raw = self.ui.dock_text.trim().to_string();
        if raw.is_empty() {
            return;
        }
        if self.dock_queue.len() >= 32 {
            self.show_toast("操作队列已满，请稍后再提交", 0xDB6D28);
            return;
        }
        if self.dock_history.last().map(|s| s.as_str()) != Some(raw.as_str()) {
            self.dock_history.push(raw.clone());
            if self.dock_history.len() > 100 {
                self.dock_history.remove(0);
            }
        }
        self.dock_history_idx = None;
        self.dock_draft.clear();
        self.ui.dock_text.clear();
        self.ui.dock_cursor_byte = 0;
        self.ui.live_route_hint = None;

        if matches!(self.ui.inline_banner, Some(InlineBanner::Blocked { .. })) {
            self.ui.inline_banner = None;
        }
        self.dock_queue.push_back((raw, self.ui.input_mode));
        self.advance_dock_queue();
        self.return_from_dock();
    }

    pub(in crate::ui::controller) fn return_from_dock(&mut self) {
        // Only synchronous prompts retain keyboard focus. A later model response
        // must not turn a terminal Enter into an accidental confirmation.
        if self.ui.inline_banner.is_none() {
            self.ui.focus_target = FocusTarget::PaneTerminal(self.layout.focused);
            self.ui.ime_preedit = None;
        }
    }

    pub(in crate::ui::controller) fn cancel_dock_queue(&mut self) {
        if matches!(self.ui.inline_banner,Some(InlineBanner::PendingCloseConfirm{..})){
            self.dock_status("cancelled");
        }
        self.dock_queue.clear();
        // 正在执行的推理仍由后台线程收尾，返回时不再执行其动作。
        self.discard_inference = self.ui.inferring;
        self.ui.inline_banner = None;
    }

    // 只排原文和提交时的输入模式。轮到该指令时再获取面板、工作目录和工具。
    pub(in crate::ui::controller) fn advance_dock_queue(&mut self) {
        while !self.ui.inferring {
            match self.ui.inline_banner {
                Some(InlineBanner::PendingConfirm { .. }
                    | InlineBanner::ManualClose { .. }
                    | InlineBanner::PendingCloseConfirm { .. }
                    | InlineBanner::BusyPaneWarning { .. }) => return,
                Some(InlineBanner::Blocked { .. } | InlineBanner::PendingFix { .. }) => {
                    self.dock_queue.clear();
                    return;
                }
                _ => {}
            }
            let Some((raw, mode)) = self.dock_queue.pop_front() else { break };
            self.dispatch_dock_input(raw, mode);
            self.feedback_finish();
        }
    }

    pub(in crate::ui::controller) fn dock_status(&mut self,code:&'static str){
        self.feedback.status(code);
        self.ui.dock_result=crate::ui::dock_status::ResultHint::new(code);
    }

    pub(in crate::ui::controller) fn model_enabled(&self) -> bool {
        !self.model_failed && (self.cfg.model_path.is_some() || self.cfg.inference_port.is_some())
    }

    pub(in crate::ui::controller) fn dispatch_dock_input(&mut self, raw: String, mode: InputMode) {
        let target_pane = self.layout.focused;
        let rec = self.registry.get(target_pane);
        let cwd = rec
            .map(|r| r.cwd.clone())
            .unwrap_or_else(|| self.cwd.to_string_lossy().into_owned());
        let files = rec.map(|r| r.ls_preview.clone()).unwrap_or_default();

        self.ui.dock_result=None;
        match classify_input(&raw, mode, &self.aliases) {
            DispatchDecision::Empty => {}
            DispatchDecision::NativePass { cmd, .. } => {
                let verdict = validate(&cmd, Path::new(&cwd), &files, &self.policy, &self.aliases);
                self.dispatch_exec(target_pane, &cmd, verdict, &raw, &cwd, &files);
            }
            DispatchDecision::NlRoute { text } => {
                self.feedback_begin(&raw);
                if self.route_project(&text) { return; }
                let offline = !self.model_enabled();
                if (offline || referent::needs_history(&text)) && self.route_reference(&text) { return; }
                if offline && self.route_handoff(&text) { return; }
                let scope = self.scoped_registry();
                let floating = crate::ui::panel_plan::floating_request(&text);
                if offline || floating {
                    if floating { self.feedback.route("local"); }
                    match crate::ui::panel_plan::local(&text, &self.layout, &scope) {
                        Ok(Some(steps)) => {
                            self.execute_intent_queue(steps, &text, target_pane);
                            return;
                        }
                        Err(message) => {
                            self.dock_status("rejected");
                            self.dock_queue.clear();
                            if message.contains("多个") {
                                self.clarify_pane(&text);
                            }
                            self.show_toast(&message, 0xDB6D28);
                            return;
                        }
                        Ok(None) => {}
                    }
                    self.dock_queue.clear();
                    if floating {
                        self.dock_status("rejected");
                        self.show_toast("请指定要悬浮或放回的面板", 0xDB6D28);
                    } else {
                        self.dock_status("unavailable");
                        self.show_toast("模型不可用，请检查模型文件", 0xDB6D28);
                    }
                    return;
                }
                self.feedback.route("qwen");
                let submitted = self.layout.clone();
                self.ui.recalled_tools.clear();
                let rects = self.layout.all_rects();
                let panes_block = scope.format_panes_prompt(target_pane, &rects);
                let env = EnvSnapshot { cwd: ".".into(), ..Default::default() };
                let env_prefix = build_env_prefix(&panes_block, &env);

                self.ui.inferring = true;
                let brain = self.brain.clone();
                let tx = self.async_tx.clone();
                let proxy = self.proxy.clone();

                if let Some(rt_h) = &self.rt {
                    rt_h.spawn(async move {
                        let res = brain
                            .infer_once(env_prefix, env, vec![], text.clone(), None)
                            .await;
                        let _ = tx.send(AsyncResult::BrainInfer {
                            raw_input: text,
                            submitted,
                            res,
                        });
                        let _ = proxy.send_event(UserEvent::Wake);
                    });
                }
            }
        }
    }

    pub(in crate::ui::controller) fn dispatch_exec(
        &mut self,
        target: PaneId,
        cmd: &str,
        verdict: Verdict,
        raw_input: &str,
        cwd: &str,
        files: &[String],
    ) {
        let cleaned = clean_cmd(cmd);
        let outcome = match verdict {
            Verdict::Allow => DispatchOutcome::Executed {
                pane: target.to_string(),
                cmd: cleaned.clone(),
                note: None,
            },
            Verdict::AutoFix { cmd: fixed, note } => {
                match validate(&fixed, Path::new(cwd), files, &self.policy, &self.aliases) {
                    Verdict::Allow => DispatchOutcome::Executed {
                        pane: target.to_string(),
                        cmd: fixed,
                        note: Some(note),
                    },
                    Verdict::Grey(r) => DispatchOutcome::PendingConfirm {
                        pane: target.to_string(),
                        preview: fixed,
                        risk: format!("{note} | {r}"),
                    },
                    Verdict::Block(r) => DispatchOutcome::Blocked { reason: r },
                    Verdict::Reject { reason, suggestion } => DispatchOutcome::PendingFix {
                        original: fixed,
                        candidates: suggestion.into_iter().collect(),
                        reason,
                    },
                    Verdict::AutoFix { cmd: f2, .. } => DispatchOutcome::Executed {
                        pane: target.to_string(),
                        cmd: f2,
                        note: Some(note),
                    },
                }
            }
            Verdict::Grey(r) => DispatchOutcome::PendingConfirm {
                pane: target.to_string(),
                preview: cleaned,
                risk: r,
            },
            Verdict::Block(r) => DispatchOutcome::Blocked { reason: r },
            Verdict::Reject { reason, suggestion } => DispatchOutcome::PendingFix {
                original: cleaned,
                candidates: suggestion.into_iter().collect(),
                reason,
            },
        };

        match outcome {
            DispatchOutcome::Executed { cmd, note, .. } => {
                if let Some(rec) = self.registry.get(target) {
                    if rec.is_busy_interactive() {
                        let fallback_cwd = PathBuf::from(&rec.cwd);
                        self.ui.inline_banner = Some(InlineBanner::BusyPaneWarning {
                            pane: target,
                            running_proc: rec.agent.as_str().to_string(),
                            cmd,
                            fallback_agent: AgentKind::Shell,
                            fallback_cwd,
                        });
                        return;
                    }
                }
                self.send_cmd_to_pane(target, &cmd, raw_input, "allow");
                if let Some(n) = note {
                    self.show_toast(&format!("[自动纠偏] {n}"), 0x3FB950);
                }
            }
            DispatchOutcome::PendingConfirm { preview, risk, .. } => {
                self.ui.inline_banner = Some(InlineBanner::PendingConfirm {
                    pane: target,
                    cmd: preview,
                    risk,
                });
            }
            DispatchOutcome::Blocked { reason } => {
                self.ui.dock_text = raw_input.to_string();
                self.ui.dock_cursor_byte = self.ui.dock_text.len();
                self.refresh_live_route_hint();
                self.show_toast(&reason, 0xF85149);
                self.ui.inline_banner = Some(InlineBanner::Blocked {
                    until_ms: now_unix_ms() + 3000,
                });
            }
            DispatchOutcome::PendingFix {
                original,
                candidates,
                reason,
            } => {
                self.show_toast(&reason, 0xDB6D28);
                self.ui.inline_banner = Some(InlineBanner::PendingFix {
                    original,
                    candidates,
                });
            }
            _ => {}
        }
    }
}
