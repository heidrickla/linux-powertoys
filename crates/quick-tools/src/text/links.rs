use url::{Url, form_urlencoded};

use super::TextError;

const MAX_REDIRECTS: usize = 8;

pub(super) fn remove_tracking(input: &str) -> Result<String, TextError> {
    let input = input.trim();
    let url = parse_http(input)?;
    let (base, fragment) = split_fragment(input);
    let Some((path, query)) = base.split_once('?') else {
        return Ok(input.to_owned());
    };

    // Signed links can depend on the original spelling and order of every field.
    if has_user_info(&url) || query.contains(';') || query.split('&').any(authentication_field) {
        return Ok(input.to_owned());
    }

    let retained: Vec<_> = query
        .split('&')
        .filter(|field| !tracking_field(field))
        .collect();
    if retained.is_empty() {
        return Ok(format!("{path}{fragment}"));
    }
    Ok(format!("{path}?{}{fragment}", retained.join("&")))
}

fn split_fragment(input: &str) -> (&str, &str) {
    input
        .find('#')
        .map_or((input, ""), |offset| input.split_at(offset))
}

fn authentication_field(field: &str) -> bool {
    let name = field_name(field);
    name.starts_with("x-amz-")
        || name.starts_with("x-goog-")
        || matches!(
            name.as_str(),
            "sig"
                | "signature"
                | "signed"
                | "signedheaders"
                | "hmac"
                | "mac"
                | "hash"
                | "digest"
                | "auth"
                | "token"
                | "access_token"
                | "auth_token"
                | "jwt"
                | "awsaccesskeyid"
                | "googleaccessid"
                | "key-pair-id"
                | "policy"
                | "oauth_signature"
                | "hdnts"
                | "hdnea"
                | "__gda__"
        )
}

fn tracking_field(field: &str) -> bool {
    matches!(
        field_name(field).as_str(),
        "utm_source"
            | "utm_medium"
            | "utm_campaign"
            | "utm_term"
            | "utm_content"
            | "utm_id"
            | "utm_source_platform"
            | "utm_creative_format"
            | "utm_marketing_tactic"
            | "gclid"
            | "dclid"
            | "gbraid"
            | "wbraid"
            | "fbclid"
            | "msclkid"
            | "igshid"
            | "twclid"
            | "ttclid"
            | "li_fat_id"
            | "mc_cid"
            | "mc_eid"
    )
}

fn field_name(field: &str) -> String {
    form_urlencoded::parse(field.as_bytes())
        .next()
        .map_or_else(String::new, |(key, _)| key.to_ascii_lowercase())
}

pub(super) fn unwrap(input: &str) -> Result<String, TextError> {
    let mut current = input.trim().to_owned();
    let mut url = parse_http(&current)?;
    for _ in 0..MAX_REDIRECTS {
        let Some(keys) = redirect_keys(&url) else {
            return Ok(current);
        };
        let mut destinations = url
            .query_pairs()
            .filter(|(key, _)| keys.contains(&key.as_ref()));
        let (_, destination) = destinations.next().ok_or(TextError::InvalidRedirect)?;
        if destinations.next().is_some() {
            return Err(TextError::InvalidRedirect);
        }
        let destination = destination.into_owned();
        url = parse_http(&destination).map_err(|_| TextError::InvalidRedirect)?;
        current = destination;
    }
    if redirect_keys(&url).is_some() {
        return Err(TextError::TooManyRedirects);
    }
    Ok(current)
}

fn redirect_keys(url: &Url) -> Option<&'static [&'static str]> {
    if has_user_info(url) || url.port().is_some() {
        return None;
    }
    match (url.host_str()?, url.path()) {
        ("www.google.com" | "google.com", "/url") => Some(&["q", "url"]),
        ("l.facebook.com" | "lm.facebook.com", "/l.php") => Some(&["u"]),
        ("duckduckgo.com", "/l" | "/l/") => Some(&["uddg"]),
        ("www.youtube.com" | "youtube.com", "/redirect") => Some(&["q"]),
        (host, "/")
            if host == "safelinks.protection.outlook.com"
                || host.ends_with(".safelinks.protection.outlook.com") =>
        {
            Some(&["url"])
        }
        _ => None,
    }
}

fn has_user_info(url: &Url) -> bool {
    !url.username().is_empty() || url.password().is_some()
}

fn parse_http(input: &str) -> Result<Url, TextError> {
    let (scheme, rest) = input.split_once("://").ok_or(TextError::InvalidUrl)?;
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        || rest.starts_with(['/', '?', '#'])
        || input
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
    {
        return Err(TextError::InvalidUrl);
    }
    Url::parse(input).map_err(|_| TextError::InvalidUrl)
}
