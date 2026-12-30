//! The `/plugin` lifecycle for [`ExternalState`] — install / remove / load
//! and the owning MCP hookup. Split out of `state.rs` under the 1000-line
//! rule: one responsibility, the `/plugin` command family's mechanics.

use super::*;

impl ExternalState {
    // ── /plugin ──────────────────────────────────────────────────────────

    pub(super) async fn plugin_add(
        &mut self,
        host: &dyn ToolHost,
        confirm: &dyn Confirm,
        source: &str,
    ) -> String {
        let source = match parse_plugin_source(source) {
            Ok(source) => source,
            Err(e) => return format!("✗ {e}"),
        };
        let plugins_root = plugins_root(&self.base_dir);
        let plan = match plan_install(&source, &plugins_root).await {
            Ok(plan) => plan,
            Err(e) => return format!("✗ plugin add failed: {e}"),
        };
        // Human review before install: full picture (capability details
        // paths/hosts) → only a human nod persists it.
        let digest = plan.digest.clone();
        let request = ApprovalRequest {
            title: format!("install plugin `{}`", digest.name),
            message: render_review(&digest),
            action_key: None,
            risk_level: RiskLevel::Sensitive,
            raw: None,
            source: None,
        };
        match confirm.confirm(request).await {
            ApprovalDecision::Deny => {
                plan.discard();
                return format!("plugin `{}` install cancelled", digest.name);
            }
            ApprovalDecision::AllowOnce | ApprovalDecision::AllowAlways => {}
        }
        let installed = match commit_install(&plan, &mut self.registry_file) {
            Ok(installed) => installed,
            Err(e) => {
                plan.discard();
                return format!("✗ plugin add failed: {e}");
            }
        };
        match self.load_plugin(host, &installed.pin.name).await {
            Ok(msgs) => {
                let name = &installed.pin.name;
                let prefix = format!("plugin.{name}.");
                // Closed loop: say "how to use it" right after install —
                // which keys are now in the tool table, what each one does
                // (descriptions from the manifest), and how to review/toggle/
                // uninstall.
                let registry = host.registry();
                let guard = registry.read().await;
                let tools: Vec<(String, String)> = guard
                    .metadatas()
                    .iter()
                    .filter(|m| m.name.starts_with(&prefix))
                    .map(|m| (m.name.clone(), m.description.clone()))
                    .collect();
                drop(guard);
                let mut out = format!("✓ {name} installed · {} tools ({prefix}*)\n", tools.len());
                for (key, desc) in &tools {
                    out.push_str(&format!("  {key:<32} {desc}\n"));
                }
                for m in msgs {
                    out.push_str(&format!("  {m}\n"));
                }
                out.push_str(&format!(
                    "→ these are model-callable tools: ask me to use them by name in chat · /plugin list to review · /tools on|off <key> to toggle · /plugin remove {name} to uninstall"
                ));
                out
            }
            Err(e) => format!("✓ {} installed, but load failed: {e}", installed.pin.name),
        }
    }

    pub(super) async fn plugin_remove(&mut self, host: &dyn ToolHost, name: &str) -> String {
        // One thing, one name: only the install name shown in the /plugin
        // list group header is accepted. Wrong shape / not installed → report
        // truthfully (no "remove failed" system-failure tone), and lay out the
        // right name.
        if !self.registry_file.plugins.contains_key(name) {
            if let Some(mid) = name
                .strip_prefix("plugin.")
                .and_then(|rest| rest.split('.').next())
                .filter(|s| !s.is_empty())
                && self.registry_file.plugins.contains_key(mid)
            {
                // They copied a tool key / namespace shape: point out the
                // owning plugin name, but don't execute on their behalf (one
                // A, one spelling — show the way, don't type for them).
                return format!(
                    "✗ `{name}` is not a plugin name — it's `{mid}`: /plugin remove {mid}"
                );
            }
            let installed: Vec<String> = self.registry_file.plugins.keys().cloned().collect();
            return if installed.is_empty() {
                format!(
                    "✗ `{name}` is not installed — no plugins installed · add one: /plugin add <path|url>"
                )
            } else {
                format!(
                    "✗ `{name}` is not installed — installed: {}",
                    installed.join(", ")
                )
            };
        }
        let plugins_root = plugins_root(&self.base_dir);
        let report = match remove_plugin(&plugins_root, &mut self.registry_file, name) {
            Ok(report) => report,
            Err(e) => return format!("✗ plugin remove failed: {e}"),
        };
        // Clean up in all three places: tool table / ledger / registry (the
        // registry is already handled in remove_plugin).
        let prefix = format!("plugin.{name}.");
        let mut keys: Vec<String> = report.identity_keys.clone();
        if let Some(runtime) = self.plugins.remove(name) {
            keys.extend(runtime.identity_keys);
            // Dropping mcp_clients here disconnects the owning server.
        }
        {
            let registry = host.registry();
            let mut guard = registry.write().await;
            // Cover keys expanded from the owning MCP server (report only
            // has the label keys).
            let live: Vec<String> = guard
                .metadatas()
                .iter()
                .map(|m| m.name.clone())
                .filter(|n| n.starts_with(&prefix))
                .collect();
            keys.extend(live);
            keys.sort();
            keys.dedup();
            for key in &keys {
                guard.remove(key);
            }
        }
        for key in &keys {
            self.disabled.remove(key);
        }
        self.ledger.remove_ledger_prefix(&report.ledger_prefix);
        let mut out = format!(
            "✓ plugin `{name}` removed · {} tools unregistered · ledger swept\n",
            keys.len()
        );
        if !report.dir_removed {
            out.push_str("  (install directory could not be deleted — remove it manually)\n");
        }
        out
    }

    /// Load an installed plugin: integrity re-verified → build rows per form
    /// → hook up the owning MCP connection. Returns notices (decent error
    /// messages for corruption/tampering; never skips the whole package, never
    /// panics).
    pub(super) async fn load_plugin(
        &mut self,
        host: &dyn ToolHost,
        name: &str,
    ) -> Result<Vec<String>, String> {
        let plugins_root = plugins_root(&self.base_dir);
        let loaded = self.loader.load(name, &self.registry_file, &plugins_root);
        let mut notices = Vec::new();
        if let Some(msg) = loaded.user_message() {
            notices.push(msg);
        }
        let mut identity_keys = loaded.identity_keys();
        {
            let registry = host.registry();
            let mut guard = registry.write().await;
            for tool in &loaded.tools {
                guard.register_arc(Arc::clone(tool));
            }
        }
        for d in &loaded.disabled {
            notices.push(format!("{} disabled — {}", d.identity, d.reason));
        }
        // Owning MCP server: keys are assigned as `plugin.{plugin}.{segment}`
        // (collisions get a suffix).
        let mut clients = Vec::new();
        for server in &loaded.mcp_servers {
            match self.connect_plugin_mcp(host, name, server).await {
                Ok((client, keys, rejected)) => {
                    notices.push(format!(
                        "plugin mcp `{}`: {} tools (plugin.{name}.*)",
                        server.label,
                        keys.len()
                    ));
                    for r in rejected {
                        notices.push(format!(
                            "plugin mcp `{}`: tool `{r}` rejected (bad name)",
                            server.label
                        ));
                    }
                    identity_keys.extend(keys);
                    clients.push(client);
                }
                Err(e) => notices.push(format!("plugin mcp `{}` not connected: {e}", server.label)),
            }
        }
        if self
            .plugins
            .insert(
                name.to_string(),
                PluginRuntime {
                    identity_keys,
                    mcp_clients: clients,
                },
            )
            .is_some()
        {
            notices.push(format!("plugin `{name}` reloaded"));
        }
        Ok(notices)
    }

    /// Owning MCP server connection + `plugin.{plugin}.{segment}` key
    /// registration.
    async fn connect_plugin_mcp(
        &self,
        host: &dyn ToolHost,
        plugin: &str,
        server: &PluginMcpServer,
    ) -> Result<(Arc<McpClient>, Vec<String>, Vec<String>), String> {
        let env = resolve_env_map(&server.env, system_env).map_err(|e| format!("env: {e}"))?;
        let transport = match (&server.command, &server.url) {
            (Some(command), _) => {
                let (program, args) = command
                    .split_first()
                    .ok_or_else(|| "empty command".to_string())?;
                let mut transport = McpTransport::stdio(program.clone(), args.to_vec());
                for (k, v) in &env {
                    transport = transport.with_env(k, v);
                }
                transport
            }
            (None, Some(url)) => {
                let headers = resolve_env_map(&server.headers, system_env)
                    .map_err(|e| format!("env: {e}"))?;
                let mut transport = McpTransport::http(url.clone());
                for (k, v) in &headers {
                    transport = transport.with_header(k, v);
                }
                transport
            }
            _ => return Err("plugin mcp server has neither command nor url".into()),
        };
        let client = Arc::new(
            McpClient::new(transport)
                .await
                .map_err(|e| format!("connect: {e}"))?,
        );
        let tools = client
            .list_tools()
            .await
            .map_err(|e| format!("list tools: {e}"))?;
        let raw_names: Vec<String> = tools.iter().map(|t| t.name.clone()).collect();
        let assignment = assign_mcp_tool_keys(plugin, &raw_names);
        let mut keys = Vec::new();
        {
            let registry = host.registry();
            let mut guard = registry.write().await;
            for (raw, key) in &assignment.keys {
                if let Some(info) = tools.iter().find(|t| &t.name == raw) {
                    let adapter =
                        McpToolAdapter::with_identity_key(key, info.clone(), Arc::clone(&client));
                    guard.register_arc(Arc::new(adapter));
                    keys.push(key.clone());
                }
            }
        }
        Ok((client, keys, assignment.rejected))
    }
}
