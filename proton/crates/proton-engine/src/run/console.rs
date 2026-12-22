//! The way into Atom's console, with the sign-in form ready to be filled in.

use super::database::PASSWORD;

/// The console's sign-in page, filled in for `who`, whoever is signed in now.
pub fn sign_in_url(console: &str, who: &str) -> String {
    format!(
        "{console}/login?reauth=1#as={}&password={}",
        escape(who),
        escape(PASSWORD)
    )
}

/// `text` as part of an address.
pub fn escape(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_escaped_in_the_address() {
        assert_eq!(
            sign_in_url("http://c", "Ana & Žo"),
            "http://c/login?reauth=1#as=Ana%20%26%20%C5%BDo&password=atom-development"
        );
    }
}
