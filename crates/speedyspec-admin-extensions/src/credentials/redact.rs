//! `_wp_admin_redact_credentials()` and `_wp_admin_redact_token()` (`AD/filesystem-credentials.php:603,660`): the
//! secrets of a request taken out of a text.

use speedyspec_wp_filesystem_contracts::FsConstants;

use super::Submitted;
use crate::ExtensionHelpers;

/// Removes the secret credential values from `text`: the password and the keys `submitted`, and the `FTP_PASS`,
/// `FTP_PUBKEY` and `FTP_PRIKEY` constants, each as it is and as `esc_html()` escapes it.
///
/// A secret of 8 or more characters goes wherever it is, inside a longer token too. A shorter one goes only as a whole
/// token: where no letter, digit or `_` is next to it on a side where the secret itself starts or ends with one, so a
/// short password does not garble the message. The longest variant goes first, so a secret inside another goes with
/// it.
///
/// The escaped variant is `helpers.esc_html( $secret )`, WordPress's own (its entity normalization and the `esc_html`
/// filter included), so it is the form an escaped error message carries. A letter or digit is Rust's `char::is_alphanumeric()`
/// (PCRE's `\p{L}` and `\p{N}`, with the few combining marks Unicode also calls alphabetic).
pub fn redact(
    helpers: &dyn ExtensionHelpers,
    text: &str,
    submitted: &Submitted,
    constants: &FsConstants,
) -> String {
    let mut secrets: Vec<&str> = ["password", "public_key", "private_key"]
        .iter()
        .filter_map(|field| submitted.get(field))
        .collect();
    secrets.extend(
        [
            &constants.ftp_pass,
            &constants.ftp_pubkey,
            &constants.ftp_prikey,
        ]
        .into_iter()
        .flatten()
        .map(|secret| secret.as_str()),
    );

    // Each variant (the secret as it is and escaped), and whether it goes anywhere.
    let mut variants: Vec<(String, bool)> = Vec::new();
    for secret in secrets.into_iter().filter(|s| !s.is_empty()) {
        let anywhere = secret.chars().count() >= 8;
        for variant in [secret.to_owned(), helpers.esc_html(secret)] {
            match variants.iter_mut().find(|(v, _)| *v == variant) {
                Some((_, goes_anywhere)) => *goes_anywhere |= anywhere,
                None => variants.push((variant, anywhere)),
            }
        }
    }
    // The longest first (a stable sort, as PHP 8's).
    variants.sort_by_key(|(variant, _)| std::cmp::Reverse(variant.len()));

    let mut text = text.to_owned();
    for (variant, anywhere) in &variants {
        text = if *anywhere {
            text.replace(variant.as_str(), "")
        } else {
            redact_token(&text, variant)
        };
    }
    text
}

/// A letter, a digit or `_` (PCRE's `[\p{L}\p{N}_]`).
fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The whole-token occurrences of `secret` removed from `text`, scanning as `preg_replace()` does.
fn redact_token(text: &str, secret: &str) -> String {
    let guard_before = secret.chars().next().is_some_and(word);
    let guard_after = secret.chars().next_back().is_some_and(word);
    let mut out = String::with_capacity(text.len());
    let mut previous: Option<char> = None;
    let mut i = 0;
    while i < text.len() {
        let rest = &text[i..];
        if let Some(tail) = rest.strip_prefix(secret) {
            let after = tail.chars().next();
            let before_ok = !guard_before || !previous.is_some_and(word);
            let after_ok = !guard_after || !after.is_some_and(word);
            if before_ok && after_ok {
                previous = secret.chars().next_back();
                i += secret.len();
                continue;
            }
        }
        let c = rest.chars().next().expect("not at the end");
        out.push(c);
        previous = Some(c);
        i += c.len_utf8();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_respect_word_boundaries() {
        assert_eq!(redact_token("abc abcd xabc abc", "abc"), " abcd xabc ");
        assert_eq!(redact_token("abc_ (abc)", "abc"), "abc_ ()");
        assert_eq!(redact_token("éabc abc", "abc"), "éabc ");
        assert_eq!(redact_token("a-b a-bc", "a-b"), " a-bc");
        // Once one is taken out, the scan goes on after it.
        assert_eq!(redact_token("abcabc", "abc"), "abcabc");
    }
}
