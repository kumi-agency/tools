use tree_sitter::{InputEdit, Node, Parser, Tree};

const MAX_ROUNDS: usize = 4;

pub fn reparse(parser: &mut Parser, text: &str, mut tree: Tree) -> Tree {
    let mut bytes = text.as_bytes().to_vec();
    for _ in 0..MAX_ROUNDS {
        let stand_ins = stand_ins(&tree, &bytes);
        if stand_ins.is_empty() {
            break;
        }
        let mut edits = Vec::new();
        for (node, stand_in) in stand_ins {
            bytes[node.byte_range()].copy_from_slice(&stand_in);
            edits.push(InputEdit {
                start_byte: node.start_byte(),
                old_end_byte: node.end_byte(),
                new_end_byte: node.end_byte(),
                start_position: node.start_position(),
                old_end_position: node.end_position(),
                new_end_position: node.end_position(),
            });
        }
        for edit in edits {
            tree.edit(&edit);
        }
        tree = parser
            .parse(&bytes, Some(&tree))
            .expect("nothing cancels parsing");
    }
    tree
}

fn stand_ins<'t>(tree: &'t Tree, text: &[u8]) -> Vec<(Node<'t>, Vec<u8>)> {
    let mut found = Vec::new();
    let mut cursor = tree.walk();
    let mut nodes = vec![tree.root_node()];
    while let Some(node) = nodes.pop() {
        if let Some(stand_in) = stand_in(node, text) {
            found.push(stand_in);
            continue;
        }
        nodes.extend(node.children(&mut cursor).filter(|child| child.has_error()));
    }
    found
}

fn stand_in<'t>(node: Node<'t>, text: &[u8]) -> Option<(Node<'t>, Vec<u8>)> {
    let blank = |node: Node<'t>| {
        let blank = |byte: &u8| match byte {
            b'\n' | b'\r' => *byte,
            _ => b' ',
        };
        Some((node, text[node.byte_range()].iter().map(blank).collect()))
    };
    let source = &text[node.byte_range()];
    let after = text[node.end_byte()..].trim_ascii_start();
    if source == b"," && node.is_error() && after.starts_with(b")") {
        return blank(node);
    }
    if source.is_empty() {
        let comma = node.prev_sibling().filter(|node| node.kind() == ",")?;
        return if after.starts_with(b")") {
            blank(comma)
        } else {
            None
        };
    }
    if (node.is_error() || matches!(node.kind(), "tuple_expression" | "pattern"))
        && let [b'(', between @ .., b')'] = source
        && between.iter().all(u8::is_ascii_whitespace)
    {
        return Some((node, [b"[", between, b"]"].concat()));
    }
    if !node.is_error() {
        return None;
    }
    if source == b"nonisolated(unsafe)" {
        return blank(node);
    }
    if source.starts_with(b"(self:") {
        return Some((node, [b"(_elf", &source[5..]].concat()));
    }
    if source.contains(&b',') && is_caught(node) {
        return blank(node);
    }
    if source.starts_with(b"@")
        && after.starts_with(b"#")
        && node.named_child_count() == 1
        && node.named_child(0)?.kind() == "attribute"
    {
        return blank(node);
    }
    None
}

fn is_caught(node: Node) -> bool {
    let mut around = node.parent();
    while let Some(node) = around {
        match node.kind() {
            "catch_block" => return true,
            "pattern" | "user_type" => around = node.parent(),
            _ => return false,
        }
    }
    false
}
