// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Reading XML elements by name. Receivers declare wrong namespaces or none, so
//! neither the namespace nor its prefix is compared.

use roxmltree::Node;

pub(super) fn is_named(node: Node<'_, '_>, name: &str) -> bool {
    node.is_element() && node.tag_name().name() == name
}

/// The element's own text, trimmed. A comment inside splits it into several
/// nodes.
pub(super) fn text_of(element: Node<'_, '_>) -> String {
    let text: String = element
        .children()
        .filter(Node::is_text)
        .filter_map(|part| part.text())
        .collect();
    text.trim().to_owned()
}

/// The text of the first child of this name, unless it is empty.
pub(super) fn child_text(node: Node<'_, '_>, name: &str) -> Option<String> {
    let child = node.children().find(|child| is_named(*child, name))?;
    Some(text_of(child)).filter(|text| !text.is_empty())
}
