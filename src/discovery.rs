use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use ureq::{Agent, http::Uri};

const SITE: &str = "https://fast.com";
const API: &str = "https://api.fast.com/netflix/speedtest/v2";
pub const FULL_SIZE: usize = 25 * 1024 * 1024;

#[derive(Clone, Default, Deserialize, Serialize)]
pub struct Location {
    pub city: Option<String>,
    pub country: Option<String>,
}

impl Location {
    pub fn label(&self) -> String {
        [self.city.as_deref(), self.country.as_deref()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(", ")
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Client {
    pub ip: Option<String>,
    pub isp: Option<String>,
    pub asn: Option<serde_json::Value>,
    pub location: Option<Location>,
}

#[derive(Clone, Deserialize)]
pub struct Target {
    pub url: String,
    pub location: Option<Location>,
}

impl Target {
    pub fn transfer_url(&self, size: usize) -> String {
        if size == FULL_SIZE {
            return self.url.clone();
        }
        let query = self.url.find('?').unwrap_or(self.url.len());
        format!(
            "{}/range/0-{}{}",
            &self.url[..query],
            size - 1,
            &self.url[query..]
        )
    }
}

#[derive(Deserialize)]
pub struct Discovery {
    pub client: Client,
    pub targets: Vec<Target>,
}

// Read one HTML attribute. Boolean attributes may precede src.
fn attribute<'a>(mut attrs: &'a str, key: &str) -> Option<&'a str> {
    loop {
        attrs = attrs.trim_start();
        let end = attrs
            .find(|c: char| c.is_ascii_whitespace() || c == '=')
            .unwrap_or(attrs.len());
        if end == 0 {
            return None;
        }
        let name = &attrs[..end];
        attrs = attrs[end..].trim_start();
        let Some(rest) = attrs.strip_prefix('=') else {
            continue;
        };
        attrs = rest.trim_start();
        let value;
        if let Some(quote @ ('\'' | '"')) = attrs.chars().next() {
            (value, attrs) = attrs[1..].split_once(quote)?;
        } else {
            let end = attrs.find(char::is_whitespace).unwrap_or(attrs.len());
            (value, attrs) = attrs.split_at(end);
        }
        if name.eq_ignore_ascii_case(key) {
            return Some(value);
        }
    }
}

fn app_script(html: &str, site: &str) -> Result<String> {
    let base = site.trim_end_matches('/');
    let site_prefix = format!("{base}/");
    for tag in html
        .split('<')
        .skip(1)
        .filter_map(|s| s.split_once('>').map(|(tag, _)| tag))
    {
        let Some((name, attrs)) = tag.split_once(char::is_whitespace) else {
            continue;
        };
        if !name.eq_ignore_ascii_case("script") {
            continue;
        }
        let Some(src) = attribute(attrs, "src") else {
            continue;
        };
        let src = src.strip_prefix(&site_prefix).unwrap_or(src);
        if src.starts_with("//") || src.contains(':') {
            continue;
        }
        let file = src
            .split(['?', '#'])
            .next()
            .unwrap_or("")
            .rsplit('/')
            .next()
            .unwrap_or("");
        if let Some(hash) = file
            .strip_prefix("app-")
            .and_then(|s| s.strip_suffix(".js"))
            && !hash.is_empty()
            && hash
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Ok(format!("{base}/{}", src.trim_start_matches('/')));
        }
    }
    Err(Error::Discovery(
        "Fast.com page contains no app-*.js script".into(),
    ))
}

fn token(js: &str) -> Result<&str> {
    for (offset, _) in js.match_indices("token") {
        let before = js[..offset].chars().next_back();
        let rest = &js[offset + 5..];
        let rest = match before {
            Some(q @ ('\'' | '"')) => rest.strip_prefix(q),
            Some(c) if c.is_ascii_alphanumeric() || c == '_' || c == '$' => None,
            _ => Some(rest),
        };
        let Some(value) = rest
            .and_then(|r| r.trim_start().strip_prefix(':'))
            .map(str::trim_start)
        else {
            continue;
        };
        let Some(quote @ ('\'' | '"')) = value.chars().next() else {
            continue;
        };
        if let Some((value, _)) = value[1..].split_once(quote)
            && !value.is_empty()
            && value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"+/=_-".contains(&b))
        {
            return Ok(value);
        }
    }
    Err(Error::Discovery(
        "Fast.com app script contains no public speed-test token".into(),
    ))
}

fn parse_targets(body: &str, https: bool) -> Result<Discovery> {
    let mut data: Discovery = serde_json::from_str(body).map_err(|e| {
        Error::Discovery(format!("Fast.com target response was not recognized: {e}"))
    })?;
    data.targets.retain(|target| {
        target.url.parse::<Uri>().is_ok_and(|uri| {
            uri.scheme_str() == Some(if https { "https" } else { "http" })
                && uri.host().is_some()
                && uri.path().ends_with("/speedtest")
        })
    });
    if data.targets.is_empty() {
        return Err(Error::Discovery(
            "Fast.com returned no usable speed-test targets".into(),
        ));
    }
    Ok(data)
}

pub fn discover(agent: &Agent, https: bool, count: usize) -> Result<Discovery> {
    discover_from(agent, SITE, API, https, count)
}

pub fn discover_from(
    agent: &Agent,
    site: &str,
    api: &str,
    https: bool,
    count: usize,
) -> Result<Discovery> {
    let fetch = |url: &str| -> Result<String> {
        Ok(agent
            .get(url)
            .call()?
            .body_mut()
            .with_config()
            .limit(4 * 1024 * 1024)
            .read_to_string()?)
    };
    let html = fetch(site).map_err(|e| Error::Discovery(format!("Fast.com page: {e}")))?;
    let js = fetch(&app_script(&html, site)?)
        .map_err(|e| Error::Discovery(format!("Fast.com script: {e}")))?;
    let response = agent
        .get(api)
        .query("https", if https { "true" } else { "false" })
        .query("token", token(&js)?)
        .query("urlCount", count.to_string())
        .call()
        .map_err(|e| Error::Discovery(format!("Fast.com target discovery: {e}")))?
        .body_mut()
        .with_config()
        .limit(1024 * 1024)
        .read_to_string()?;
    parse_targets(&response, https)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_script_among_unrelated_assets() {
        let html = r#"<script src='old.js'></script><SCRIPT defer data-src="bad" SRC = '/js/app-a123.js?v=1'></SCRIPT>"#;
        assert_eq!(
            app_script(html, SITE).unwrap(),
            "https://fast.com/js/app-a123.js?v=1"
        );
        for bad in [
            "<link href='/app-1.js'>",
            "<script src='https://elsewhere.test/app-a.js'>",
            "<script data-src='/app-a.js'>",
        ] {
            assert!(app_script(bad, SITE).is_err());
        }
    }

    #[test]
    fn handles_minified_and_quoted_tokens() {
        for source in [
            "{token:\"ab+=/cd\"}",
            "{'token' : 'ab+=/cd'}",
            "token:null,other_token:'bad', token : 'ab+=/cd'",
        ] {
            assert_eq!(token(source).unwrap(), "ab+=/cd");
        }
        assert!(token("mytoken:'abc',token:''").is_err());
    }

    #[test]
    fn parses_discovery_regression_fixtures() {
        let html = include_str!("../tests/fixtures/fast-com/home.html");
        let js = include_str!("../tests/fixtures/fast-com/app.js");
        let targets = include_str!("../tests/fixtures/fast-com/targets.json");
        assert_eq!(
            app_script(html, SITE).unwrap(),
            "https://fast.com/js/app-fixture-01.js"
        );
        assert_eq!(token(js).unwrap(), "fixture-token_123");
        let data = parse_targets(targets, true).unwrap();
        assert_eq!(data.targets.len(), 1);
        assert_eq!(data.client.ip.as_deref(), Some("203.0.113.7"));
        assert_eq!(
            data.targets[0].location.as_ref().unwrap().label(),
            "Lab, ID"
        );
    }

    #[test]
    fn reports_unrecognized_target_response_with_context() {
        let error = match parse_targets("not json", true) {
            Ok(_) => panic!("invalid response unexpectedly parsed"),
            Err(error) => error,
        };
        assert!(
            error
                .to_string()
                .contains("Fast.com target response was not recognized")
        );
    }

    #[test]
    fn parses_api_and_preserves_signed_query_bytes() {
        let json = r#"{"client":{"ip":"127.0.0.1","asn":"AS1","isp":"Test","location":{"country":"ID","city":"Lab"}},"targets":[{"url":"https://a.test/speedtest?sig=%2B/speedtest&x=2","location":{"country":"ID"}}]}"#;
        let data = parse_targets(json, true).unwrap();
        assert_eq!(data.client.location.unwrap().label(), "Lab, ID");
        assert_eq!(
            data.targets[0].transfer_url(1),
            "https://a.test/speedtest/range/0-0?sig=%2B/speedtest&x=2"
        );
        assert_eq!(
            data.targets[0].transfer_url(2048),
            "https://a.test/speedtest/range/0-2047?sig=%2B/speedtest&x=2"
        );
        assert_eq!(data.targets[0].transfer_url(FULL_SIZE), data.targets[0].url);
        assert!(parse_targets(json, false).is_err());
        assert!(parse_targets(r#"{"client":{},"targets":[]}"#, true).is_err());
    }
}
