// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The tools an agent can call, by name. Each [`Tool`] has a description
//! and an input schema, which `tools/list` gives the agent, the names of
//! its arguments that are paths, which the handler checks against the agent
//! folders before the tool runs, and the function that runs it.
//!
//! The registry's own tool is `ping`, which reads nothing and answers
//! `pong`: a way for an agent to check that it is connected and allowed.
//! SigilEdit adds its own tools to it (`sigiledit::agent::tools`).

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{Value, json};

use crate::handler::SessionContext;
use crate::protocol::text_result;

/// What a tool does with its arguments, already checked by the handler:
/// its result, as `tools/call` returns it, or an error message, which the
/// agent gets as a tool error.
pub type ToolFn = Arc<dyn Fn(&Value, &dyn SessionContext) -> Result<Value, String> + Send + Sync>;

/// One tool: see the module documentation.
#[derive(Clone)]
pub struct Tool {
    /// The tool's name, such as `ping`.
    pub name: &'static str,
    /// What the tool does, for the agent.
    pub description: &'static str,
    /// The JSON Schema of its arguments.
    pub input_schema: Value,
    /// The arguments that hold a path, or a list of paths: each is checked
    /// against the agent folders and replaced by the path resolved before
    /// the tool runs.
    pub path_arguments: &'static [&'static str],
    /// Runs the tool.
    pub run: ToolFn,
}

impl std::fmt::Debug for Tool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tool")
            .field("name", &self.name)
            .field("path_arguments", &self.path_arguments)
            .finish_non_exhaustive()
    }
}

/// The tools, by name.
#[derive(Clone, Debug, Default)]
pub struct ToolRegistry {
    tools: BTreeMap<&'static str, Tool>,
}

impl ToolRegistry {
    /// No tools.
    pub fn empty() -> Self {
        Self::default()
    }

    /// The tools every server has: `ping`.
    pub fn with_builtins() -> Self {
        let mut registry = Self::empty();
        registry.add(ping());
        registry
    }

    /// Adds `tool`, replacing one of the same name.
    pub fn add(&mut self, tool: Tool) {
        self.tools.insert(tool.name, tool);
    }

    /// The tool named `name`.
    pub fn get(&self, name: &str) -> Option<&Tool> {
        self.tools.get(name)
    }

    /// The tools' names, in order.
    pub fn names(&self) -> Vec<&'static str> {
        self.tools.keys().copied().collect()
    }

    /// `tools/list`'s result: each tool's name, description and input
    /// schema. It holds no tag data.
    pub fn list(&self) -> Value {
        let tools: Vec<Value> = self
            .tools
            .values()
            .map(|tool| {
                json!({
                    "name": tool.name,
                    "description": tool.description,
                    "inputSchema": tool.input_schema,
                })
            })
            .collect();
        json!({ "tools": tools })
    }
}

/// `ping`: answers `pong`, and reads nothing.
fn ping() -> Tool {
    Tool {
        name: "ping",
        description: "Checks that SigilEdit is connected and that the user allowed this agent. \
                      Answers \"pong\" and reads nothing.",
        input_schema: json!({ "type": "object", "properties": {}, "additionalProperties": false }),
        path_arguments: &[],
        run: Arc::new(|_, _| Ok(text_result("pong"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_builtins_are_ping_alone() {
        let registry = ToolRegistry::with_builtins();
        assert_eq!(registry.names(), ["ping"]);
        let list = registry.list();
        assert_eq!(list["tools"][0]["name"], "ping");
        assert!(list["tools"][0]["inputSchema"].is_object());
        assert_eq!(ToolRegistry::empty().list(), json!({ "tools": [] }));
    }

    #[test]
    fn a_tool_added_replaces_one_of_its_name() {
        let mut registry = ToolRegistry::with_builtins();
        let mut other = ping();
        other.description = "Another ping.";
        registry.add(other);
        assert_eq!(registry.names(), ["ping"]);
        assert_eq!(registry.get("ping").unwrap().description, "Another ping.");
        assert!(registry.get("save").is_none());
    }
}
