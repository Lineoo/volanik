//! Snapshot of the egui accessibility tree.
//!
//! egui builds an [`accesskit`] tree for every frame. That tree contains the
//! same information a screen reader sees: widget roles, labels, values,
//! bounds, focus and the actions a widget supports. It is therefore a good
//! machine-readable representation of the egui widget tree.

use std::collections::{HashMap, HashSet};

use egui::accesskit;
use serde_json::{Value, json};

/// A single widget (or container) in the egui tree.
///
/// `id` is the egui widget id. All ids are serialized as decimal strings
/// because they are 64 bit hashes and do not fit in a JavaScript number.
#[derive(Debug, Clone)]
pub struct UiNode {
    pub id: u64,
    pub parent: Option<u64>,
    pub children: Vec<u64>,
    pub role: String,
    pub label: Option<String>,
    pub value: Option<String>,
    /// Nearest preceding sibling text, e.g. the "速度" label next to a
    /// SpinButton whose own accessible label is just its unit.
    pub context: Option<String>,
    pub description: Option<String>,
    /// Bounds in egui points: `[x0, y0, x1, y1]`.
    pub bounds: Option<[f32; 4]>,
    pub numeric_value: Option<f64>,
    pub min_value: Option<f64>,
    pub max_value: Option<f64>,
    pub step: Option<f64>,
    pub actions: Vec<&'static str>,
    pub focused: bool,
    pub disabled: bool,
    pub selected: Option<bool>,
    pub expanded: Option<bool>,
    pub toggled: Option<String>,
}

impl UiNode {
    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id.to_string(),
            "parent": self.parent.map(|id| id.to_string()),
            "children": self.children.iter().map(|id| id.to_string()).collect::<Vec<_>>(),
            "role": self.role,
            "label": self.label,
            "value": self.value,
            "context": self.context,
            "description": self.description,
            "bounds": self.bounds.map(|[x0, y0, x1, y1]| json!({
                "x0": x0,
                "y0": y0,
                "x1": x1,
                "y1": y1,
            })),
            "numeric_value": self.numeric_value,
            "min_value": self.min_value,
            "max_value": self.max_value,
            "step": self.step,
            "actions": self.actions,
            "focused": self.focused,
            "disabled": self.disabled,
            "selected": self.selected,
            "expanded": self.expanded,
            "toggled": self.toggled,
        })
    }

    /// Does this node match every non-empty filter field?
    pub fn matches(&self, query: &NodeQuery) -> bool {
        if let Some(id) = query.id
            && self.id != id
        {
            return false;
        }
        if let Some(role) = &query.role
            && !self.role.eq_ignore_ascii_case(role)
        {
            return false;
        }
        if let Some(action) = &query.action
            && !self
                .actions
                .iter()
                .any(|candidate| candidate.eq_ignore_ascii_case(action))
        {
            return false;
        }
        if let Some(label) = &query.label
            && !text_matches(self.label.as_deref(), label, query.contains)
            && !text_matches(self.value.as_deref(), label, query.contains)
        {
            return false;
        }
        if let Some(context) = &query.context
            && !text_matches(self.context.as_deref(), context, query.contains)
        {
            return false;
        }
        if let Some(value) = &query.value
            && !text_matches(self.value.as_deref(), value, query.contains)
        {
            return false;
        }
        true
    }

    /// Match everything except the label, used when falling back to the
    /// text of the preceding sibling (`context`).
    fn matches_except_label(&self, query: &NodeQuery) -> bool {
        if let Some(id) = query.id
            && self.id != id
        {
            return false;
        }
        if let Some(role) = &query.role
            && !self.role.eq_ignore_ascii_case(role)
        {
            return false;
        }
        if let Some(action) = &query.action
            && !self
                .actions
                .iter()
                .any(|candidate| candidate.eq_ignore_ascii_case(action))
        {
            return false;
        }
        if let Some(value) = &query.value
            && !text_matches(self.value.as_deref(), value, query.contains)
        {
            return false;
        }
        if let Some(context) = &query.context
            && !text_matches(self.context.as_deref(), context, query.contains)
        {
            return false;
        }
        true
    }

    /// Is this a widget that is meaningful to click or edit?
    pub fn is_input(&self) -> bool {
        role_is_input(&self.role)
    }
}

/// Controls that usually rely on a separate Label sibling for their name.
fn role_wants_context(role: &str) -> bool {
    matches!(
        role,
        "Slider"
            | "SpinButton"
            | "TextInput"
            | "MultilineTextInput"
            | "SearchInput"
            | "PasswordInput"
            | "EmailInput"
            | "UrlInput"
            | "PhoneNumberInput"
            | "ComboBox"
            | "EditableComboBox"
            | "ColorWell"
    )
}

fn role_is_input(role: &str) -> bool {
    matches!(
        role,
        "Button"
            | "CheckBox"
            | "RadioButton"
            | "Slider"
            | "SpinButton"
            | "TextInput"
            | "MultilineTextInput"
            | "SearchInput"
            | "PasswordInput"
            | "EmailInput"
            | "UrlInput"
            | "PhoneNumberInput"
            | "ComboBox"
            | "EditableComboBox"
            | "ColorWell"
            | "MenuItem"
            | "MenuItemCheckBox"
            | "MenuItemRadio"
            | "Switch"
            | "Tab"
            | "TreeItem"
            | "ListBoxOption"
    )
}

/// Filter/selector for nodes in a [`UiTree`].
#[derive(Debug, Clone, Default)]
pub struct NodeQuery {
    pub id: Option<u64>,
    pub label: Option<String>,
    /// Match the text of the label that precedes this widget.
    pub context: Option<String>,
    pub role: Option<String>,
    pub action: Option<String>,
    pub value: Option<String>,
    /// Pick the n-th match when several nodes match the other filters.
    pub index: Option<usize>,
    /// Match labels/values by substring instead of exactly.
    pub contains: bool,
}

impl NodeQuery {
    pub fn is_empty(&self) -> bool {
        self.id.is_none()
            && self.label.is_none()
            && self.context.is_none()
            && self.role.is_none()
            && self.action.is_none()
            && self.value.is_none()
    }
}

fn text_matches(candidate: Option<&str>, needle: &str, contains: bool) -> bool {
    let Some(candidate) = candidate else {
        return false;
    };
    if contains {
        candidate.contains(needle)
    } else {
        candidate == needle
    }
}

/// The whole widget tree for one frame.
#[derive(Debug, Clone, Default)]
pub struct UiTree {
    pub frame: u64,
    pub visible: bool,
    pub screen: [u32; 2],
    pub pixels_per_point: f32,
    pub focused: Option<u64>,
    /// Pre-order list of all reachable widgets.
    pub nodes: Vec<UiNode>,
    index: HashMap<u64, usize>,
}

impl UiTree {
    pub fn empty(frame: u64, visible: bool, screen: [u32; 2], pixels_per_point: f32) -> Self {
        Self {
            frame,
            visible,
            screen,
            pixels_per_point,
            focused: None,
            nodes: Vec::new(),
            index: HashMap::new(),
        }
    }

    /// Snapshot used while the debug overlay is hidden.
    pub fn hidden(frame: u64, screen: [u32; 2], pixels_per_point: f32) -> Self {
        Self::empty(frame, false, screen, pixels_per_point)
    }

    /// Build a snapshot from the accesskit update emitted by egui.
    ///
    /// egui emits the full set of nodes on every frame, so this does not need
    /// to merge with a previous tree.
    pub fn from_accesskit(
        frame: u64,
        visible: bool,
        screen: [u32; 2],
        pixels_per_point: f32,
        update: accesskit::TreeUpdate,
    ) -> Self {
        let focused = Some(update.focus.0);
        let nodes_by_id: HashMap<u64, accesskit::Node> = update
            .nodes
            .into_iter()
            .map(|(id, node)| (id.0, node))
            .collect();

        let root = egui::accesskit_root_id().accesskit_id().0;

        // Walk the tree from the root. `visited` guards against malformed
        // child lists and cycles.
        let mut nodes = Vec::with_capacity(nodes_by_id.len());
        let mut visited = HashSet::new();
        let mut stack = vec![(root, None)];

        while let Some((id, parent)) = stack.pop() {
            if !visited.insert(id) {
                continue;
            }
            let Some(node) = nodes_by_id.get(&id) else {
                continue;
            };
            if node.is_hidden() {
                continue;
            }

            // Push in reverse so that the first child is visited first.
            for child in node.children().iter().rev() {
                stack.push((child.0, Some(id)));
            }

            nodes.push(UiNode {
                id,
                parent,
                children: node.children().iter().map(|child| child.0).collect(),
                role: format!("{:?}", node.role()),
                label: node.label().map(ToOwned::to_owned),
                value: node.value().map(ToOwned::to_owned),
                context: None,
                description: node.description().map(ToOwned::to_owned),
                bounds: node.bounds().map(|rect| {
                    [
                        rect.x0 as f32,
                        rect.y0 as f32,
                        rect.x1 as f32,
                        rect.y1 as f32,
                    ]
                }),
                numeric_value: node.numeric_value(),
                min_value: node.min_numeric_value(),
                max_value: node.max_numeric_value(),
                step: node.numeric_value_step(),
                actions: action_names(node),
                focused: focused == Some(id),
                disabled: node.is_disabled(),
                selected: node.is_selected(),
                expanded: node.is_expanded(),
                toggled: node
                    .toggled()
                    .map(|value| format!("{value:?}").to_lowercase()),
            });
        }

        // Drop child links to nodes that were hidden or unreachable, so the
        // serialized tree can be followed without dangling ids.
        let included: HashSet<u64> = nodes.iter().map(|node| node.id).collect();
        for node in &mut nodes {
            node.children.retain(|child| included.contains(child));
        }
        let index: HashMap<u64, usize> = nodes
            .iter()
            .enumerate()
            .map(|(index, node)| (node.id, index))
            .collect();

        // Give controls a hint about the label they sit next to. egui lays
        // out forms as `label, input` siblings, but only the label node
        // carries the text.
        for position in 0..nodes.len() {
            if !role_wants_context(&nodes[position].role) {
                continue;
            }
            let Some(parent) = nodes[position].parent else {
                continue;
            };
            let Some(&parent_index) = index.get(&parent) else {
                continue;
            };
            let Some(sibling_index) = nodes[parent_index]
                .children
                .iter()
                .position(|child| *child == nodes[position].id)
            else {
                continue;
            };
            let context = nodes[parent_index].children[..sibling_index]
                .iter()
                .rev()
                .find_map(|child| {
                    let node = &nodes[*index.get(child)?];
                    node.label.clone().or_else(|| node.value.clone())
                });
            nodes[position].context = context;
        }

        Self {
            frame,
            visible,
            screen,
            pixels_per_point,
            focused,
            nodes,
            index,
        }
    }

    pub fn node(&self, id: u64) -> Option<&UiNode> {
        self.index.get(&id).map(|index| &self.nodes[*index])
    }

    /// Resolve a filter for a specific action.
    ///
    /// When several nodes match (a label and the input next to it, for
    /// example), prefer nodes that support the requested capability and
    /// interactive widgets over labels/text runs.
    pub fn resolve_for(
        &self,
        query: &NodeQuery,
        capability: Option<&str>,
    ) -> Result<&UiNode, String> {
        if let Some(id) = query.id {
            return self
                .node(id)
                .ok_or_else(|| format!("no node with id {id} in the current tree"));
        }

        let own: Vec<&UiNode> = self
            .nodes
            .iter()
            .filter(|node| node.matches(query))
            .collect();

        // `label` targets often name a control by the label next to it:
        // egui emits the Label and the input as separate siblings. Try the
        // exact label first, then fall back to the preceding sibling text,
        // but only when that gives us a real input widget.
        let contextual: Vec<&UiNode> = match (&query.label, &query.context) {
            (Some(label), None) => self
                .nodes
                .iter()
                .filter(|node| {
                    node.matches_except_label(query)
                        && text_matches(node.context.as_deref(), label, query.contains)
                })
                .collect(),
            _ => Vec::new(),
        };

        let mut matches = if own.is_empty() {
            contextual
        } else {
            let own_is_input = own.iter().any(|node| node.is_input());
            let contextual_has_input = contextual.iter().any(|node| node.is_input());
            if contextual_has_input && !own_is_input {
                contextual
            } else {
                own
            }
        };

        if matches.is_empty() {
            return Err(format!("no node matches {}", describe_query(query)));
        }

        if let Some(capability) = capability {
            let capable: Vec<&UiNode> = matches
                .iter()
                .copied()
                .filter(|node| {
                    node.actions
                        .iter()
                        .any(|action| action.eq_ignore_ascii_case(capability))
                })
                .collect();
            if capable.is_empty() {
                return Err(format!(
                    "{} nodes match {} but none support {capability}",
                    matches.len(),
                    describe_query(query)
                ));
            }
            matches = capable;
        }

        let inputs: Vec<&UiNode> = matches
            .iter()
            .copied()
            .filter(|node| node.is_input())
            .collect();
        if !inputs.is_empty() {
            matches = inputs;
        }

        if let Some(index) = query.index {
            return matches.get(index).copied().ok_or_else(|| {
                format!(
                    "index {index} is out of range: {} nodes match {}",
                    matches.len(),
                    describe_query(query)
                )
            });
        }

        match matches.as_slice() {
            [] => Err(format!("no node matches {}", describe_query(query))),
            [node] => Ok(node),
            many => {
                let candidates = many
                    .iter()
                    .take(8)
                    .map(|node| {
                        let mut text = format!("{} {}", node.id, node.role);
                        if let Some(label) = node.label.as_deref() {
                            text.push_str(&format!(" label={label:?}"));
                        }
                        if let Some(value) = node.value.as_deref() {
                            text.push_str(&format!(" value={value:?}"));
                        }
                        if let Some(context) = node.context.as_deref() {
                            text.push_str(&format!(" context={context:?}"));
                        }
                        text
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                Err(format!(
                    "{} nodes match {}: {candidates}; add \"role\" or \"index\"",
                    many.len(),
                    describe_query(query)
                ))
            }
        }
    }

    /// Serialize the whole tree, or only nodes matching `query`.
    pub fn to_json(&self, query: &NodeQuery) -> Value {
        let filtered = !query.is_empty() || query.index.is_some();
        let matched: Vec<&UiNode> = if query.is_empty() {
            self.nodes.iter().collect()
        } else {
            self.nodes
                .iter()
                .filter(|node| node.matches(query))
                .collect()
        };
        let selected: Vec<Value> = match query.index {
            Some(index) => matched
                .get(index)
                .map(|node| node.to_json())
                .into_iter()
                .collect(),
            None => matched.iter().map(|node| node.to_json()).collect(),
        };

        json!({
            "ok": true,
            "frame": self.frame,
            "visible": self.visible,
            "screen": {
                "width": self.screen[0],
                "height": self.screen[1],
            },
            "pixels_per_point": self.pixels_per_point,
            "focused": self.focused.map(|id| id.to_string()),
            "count": selected.len(),
            "filtered": filtered,
            "nodes": selected,
        })
    }
}

fn describe_query(query: &NodeQuery) -> String {
    let mut parts = Vec::new();
    if let Some(label) = &query.label {
        parts.push(format!("label={label:?}"));
    }
    if let Some(context) = &query.context {
        parts.push(format!("context={context:?}"));
    }
    if let Some(role) = &query.role {
        parts.push(format!("role={role:?}"));
    }
    if let Some(action) = &query.action {
        parts.push(format!("action={action:?}"));
    }
    if let Some(value) = &query.value {
        parts.push(format!("value={value:?}"));
    }
    if query.contains {
        parts.push("contains=true".to_owned());
    }
    if parts.is_empty() {
        "an empty query".to_owned()
    } else {
        parts.join(", ")
    }
}

/// Actions that a client may invoke, in a stable order.
const ACTION_NAMES: &[(accesskit::Action, &str)] = &[
    (accesskit::Action::Click, "click"),
    (accesskit::Action::Focus, "focus"),
    (accesskit::Action::Blur, "blur"),
    (accesskit::Action::SetValue, "set_value"),
    (accesskit::Action::Increment, "increment"),
    (accesskit::Action::Decrement, "decrement"),
    (accesskit::Action::Expand, "expand"),
    (accesskit::Action::Collapse, "collapse"),
    (accesskit::Action::ScrollIntoView, "scroll_into_view"),
    (accesskit::Action::ScrollUp, "scroll_up"),
    (accesskit::Action::ScrollDown, "scroll_down"),
    (accesskit::Action::ScrollLeft, "scroll_left"),
    (accesskit::Action::ScrollRight, "scroll_right"),
    (
        accesskit::Action::ReplaceSelectedText,
        "replace_selected_text",
    ),
    (accesskit::Action::SetTextSelection, "set_text_selection"),
    (accesskit::Action::ShowTooltip, "show_tooltip"),
    (accesskit::Action::HideTooltip, "hide_tooltip"),
];

fn action_names(node: &accesskit::Node) -> Vec<&'static str> {
    ACTION_NAMES
        .iter()
        .filter(|(action, _)| node.supports_action(*action))
        .map(|(_, name)| *name)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(
        id: u64,
        parent: Option<u64>,
        role: &str,
        label: Option<&str>,
        value: Option<&str>,
        context: Option<&str>,
        actions: Vec<&'static str>,
    ) -> UiNode {
        UiNode {
            id,
            parent,
            children: Vec::new(),
            role: role.to_owned(),
            label: label.map(ToOwned::to_owned),
            value: value.map(ToOwned::to_owned),
            context: context.map(ToOwned::to_owned),
            description: None,
            bounds: None,
            numeric_value: None,
            min_value: None,
            max_value: None,
            step: None,
            actions,
            focused: false,
            disabled: false,
            selected: None,
            expanded: None,
            toggled: None,
        }
    }

    fn tree(nodes: Vec<UiNode>) -> UiTree {
        let index = nodes
            .iter()
            .enumerate()
            .map(|(index, node)| (node.id, index))
            .collect();
        UiTree {
            frame: 1,
            visible: true,
            screen: [800, 600],
            pixels_per_point: 1.0,
            focused: None,
            nodes,
            index,
        }
    }

    fn sample_tree() -> UiTree {
        let mut label = node(1, None, "Label", None, Some("速度"), None, vec!["click"]);
        label.children = vec![2];
        let spin = node(
            2,
            Some(1),
            "SpinButton",
            Some("m/s"),
            Some("1000 m/s"),
            Some("速度"),
            vec!["click", "set_value", "increment"],
        );
        let button = node(3, None, "Button", Some("重置"), None, None, vec!["click"]);
        tree(vec![label, spin, button])
    }

    #[test]
    fn label_targets_the_input_next_to_it() {
        let tree = sample_tree();

        let query = NodeQuery {
            label: Some("速度".to_owned()),
            ..NodeQuery::default()
        };
        let node = tree.resolve_for(&query, Some("set_value")).unwrap();
        assert_eq!(node.id, 2);

        let node = tree.resolve_for(&query, Some("click")).unwrap();
        assert_eq!(node.id, 2, "labels are not preferred over input widgets");
    }

    #[test]
    fn button_labels_do_not_bleed_into_siblings() {
        let tree = sample_tree();
        let query = NodeQuery {
            label: Some("重置".to_owned()),
            ..NodeQuery::default()
        };
        let node = tree.resolve_for(&query, Some("click")).unwrap();
        assert_eq!(node.id, 3);
    }

    #[test]
    fn context_filter_is_explicit() {
        let tree = sample_tree();
        let query = NodeQuery {
            context: Some("速度".to_owned()),
            ..NodeQuery::default()
        };
        let node = tree.resolve_for(&query, Some("set_value")).unwrap();
        assert_eq!(node.id, 2);

        let json = tree.to_json(&query);
        assert_eq!(json["count"], 1);
        assert_eq!(json["nodes"][0]["id"], "2");
    }

    #[test]
    fn unsupported_capability_is_reported() {
        let tree = sample_tree();
        let query = NodeQuery {
            label: Some("速度".to_owned()),
            ..NodeQuery::default()
        };
        let error = tree.resolve_for(&query, Some("focus")).unwrap_err();
        assert!(error.contains("none support focus"), "{error}");
    }
}
