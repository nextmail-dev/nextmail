use async_imap::types::NameAttribute;
use base64::{engine::general_purpose::STANDARD, Engine as _};

use crate::core::MailboxRole;

pub(super) fn mailbox_role(name: &str, attributes: &[NameAttribute<'_>]) -> MailboxRole {
    if name.eq_ignore_ascii_case("INBOX") {
        return MailboxRole::Inbox;
    }
    for attribute in attributes {
        match attribute {
            NameAttribute::Archive => return MailboxRole::Archive,
            NameAttribute::Drafts => return MailboxRole::Drafts,
            NameAttribute::Junk => return MailboxRole::Junk,
            NameAttribute::Sent => return MailboxRole::Sent,
            NameAttribute::Trash => return MailboxRole::Trash,
            _ => {}
        }
    }
    match name.trim().to_ascii_lowercase().as_str() {
        "sent" | "sent items" | "sent messages" => MailboxRole::Sent,
        "draft" | "drafts" => MailboxRole::Drafts,
        "trash" | "deleted" | "deleted items" => MailboxRole::Trash,
        "junk" | "junk e-mail" | "junk email" | "spam" => MailboxRole::Junk,
        "archive" | "archives" => MailboxRole::Archive,
        _ => MailboxRole::Other,
    }
}

pub(super) fn mailbox_leaf_display_name<'a>(
    display_name: &'a str,
    delimiter: Option<&str>,
) -> &'a str {
    let Some(delimiter) = delimiter.filter(|delimiter| !delimiter.is_empty()) else {
        return display_name;
    };

    display_name
        .rsplit_once(delimiter)
        .map(|(_, leaf)| leaf)
        .filter(|leaf| !leaf.is_empty())
        .unwrap_or(display_name)
}

pub fn decode_modified_utf7(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut cursor = 0;
    while let Some(relative_start) = input[cursor..].find('&') {
        let start = cursor + relative_start;
        output.push_str(&input[cursor..start]);
        let Some(relative_end) = input[start + 1..].find('-') else {
            output.push_str(&input[start..]);
            return output;
        };
        let end = start + 1 + relative_end;
        let encoded = &input[start + 1..end];
        if encoded.is_empty() {
            output.push('&');
        } else if let Some(decoded) = decode_modified_utf7_segment(encoded) {
            output.push_str(&decoded);
        } else {
            output.push_str(&input[start..=end]);
        }
        cursor = end + 1;
    }
    output.push_str(&input[cursor..]);
    output
}

pub(super) fn encode_modified_utf7(input: &str) -> String {
    fn flush_encoded(output: &mut String, encoded: &mut Vec<u8>) {
        if encoded.is_empty() {
            return;
        }
        let value = STANDARD
            .encode(encoded.as_slice())
            .trim_end_matches('=')
            .replace('/', ",");
        output.push('&');
        output.push_str(&value);
        output.push('-');
        encoded.clear();
    }

    let mut output = String::with_capacity(input.len());
    let mut encoded = Vec::new();
    for character in input.chars() {
        if (' '..='~').contains(&character) && character != '&' {
            flush_encoded(&mut output, &mut encoded);
            output.push(character);
        } else if character == '&' {
            flush_encoded(&mut output, &mut encoded);
            output.push_str("&-");
        } else {
            for unit in character.encode_utf16(&mut [0; 2]) {
                encoded.extend_from_slice(&unit.to_be_bytes());
            }
        }
    }
    flush_encoded(&mut output, &mut encoded);
    output
}

fn decode_modified_utf7_segment(encoded: &str) -> Option<String> {
    let mut standard = encoded.replace(',', "/");
    while !standard.len().is_multiple_of(4) {
        standard.push('=');
    }
    let bytes = STANDARD.decode(standard).ok()?;
    if bytes.len() % 2 != 0 {
        return None;
    }
    let utf16 = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_be_bytes(*pair))
        .collect::<Vec<_>>();
    String::from_utf16(&utf16).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_mailbox_names_and_recognizes_roles() {
        assert_eq!(decode_modified_utf7("INBOX"), "INBOX");
        assert_eq!(decode_modified_utf7("A&-B"), "A&B");
        assert_eq!(decode_modified_utf7("&U,BTFw-"), "台北");
        assert_eq!(decode_modified_utf7("&ZeVnLIqe-"), "日本語");
        assert_eq!(encode_modified_utf7("INBOX"), "INBOX");
        assert_eq!(encode_modified_utf7("A&B"), "A&-B");
        assert_eq!(encode_modified_utf7("台北"), "&U,BTFw-");
        assert_eq!(encode_modified_utf7("日本語"), "&ZeVnLIqe-");
        assert_eq!(
            decode_modified_utf7(&encode_modified_utf7("项目 & 2026")),
            "项目 & 2026"
        );
        assert_eq!(
            mailbox_leaf_display_name("Projects/2026", Some("/")),
            "2026"
        );
        assert_eq!(mailbox_leaf_display_name("Archive.2025", Some(".")), "2025");
        assert_eq!(
            mailbox_leaf_display_name("Projects/2026", None),
            "Projects/2026"
        );
        assert_eq!(
            mailbox_leaf_display_name("Projects/", Some("/")),
            "Projects/"
        );
        assert_eq!(mailbox_role("Drafts", &[]), MailboxRole::Drafts);
        assert_eq!(mailbox_role("Sent Items", &[]), MailboxRole::Sent);
    }
}
