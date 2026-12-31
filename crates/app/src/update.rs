//! Looks for a newer version on GitHub. This is the only thing in Lookback that
//! uses the internet, and it only happens if the person wants it.

use anyhow::Context;
use windows::{
    Foundation::Uri,
    Web::Http::{HttpClient, HttpStatusCode},
    core::{HSTRING, h},
};

pub const DOWNLOAD_PAGE: &str = "https://github.com/ImForge/Lookback/releases/latest";
const ASK: &str = "https://api.github.com/repos/ImForge/Lookback/releases/latest";

/// Returns the newest version if this one is older. This can take seconds.
pub fn newer_version() -> anyhow::Result<Option<String>> {
    let answer = ask().context("GitHub could not be reached")?;
    let Some(answer) = answer else {
        return Ok(None);
    };
    let newest =
        version_in(&answer).context("GitHub gave an answer that Lookback does not know")?;
    let this = parse(env!("CARGO_PKG_VERSION")).expect("cargo checks this");
    Ok((newest > this).then(|| format!("{}.{}.{}", newest[0], newest[1], newest[2])))
}

/// Returns `None` if nothing was released yet.
fn ask() -> anyhow::Result<Option<String>> {
    let client = HttpClient::new()?;
    // GitHub refuses programs that do not say what they are.
    let name = HSTRING::from(concat!("Lookback/", env!("CARGO_PKG_VERSION")));
    let headers = client.DefaultRequestHeaders()?;
    headers.TryAppendWithoutValidation(h!("User-Agent"), &name)?;
    let address = Uri::CreateUri(&HSTRING::from(ASK))?;
    let answer = client.GetAsync(&address)?.join()?;
    if answer.StatusCode()? == HttpStatusCode::NotFound {
        return Ok(None);
    }
    let text = answer
        .EnsureSuccessStatusCode()?
        .Content()?
        .ReadAsStringAsync()?
        .join()?;
    Ok(Some(text.to_string_lossy()))
}

fn version_in(answer: &str) -> Option<[u32; 3]> {
    let answer: serde_json::Value = serde_json::from_str(answer).ok()?;
    parse(answer["tag_name"].as_str()?.trim_start_matches('v'))
}

fn parse(version: &str) -> Option<[u32; 3]> {
    let numbers: Option<Vec<u32>> = version.split('.').map(|part| part.parse().ok()).collect();
    numbers?.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run it with `cargo test -p lookback -- --ignored`.
    #[test]
    #[ignore = "uses the internet"]
    fn github_answers() {
        println!("{:?}", newer_version().unwrap());
    }

    #[test]
    fn finds_the_version_in_an_answer() {
        assert_eq!(version_in(r#"{"tag_name": "v1.10.2"}"#), Some([1, 10, 2]));
        assert!(parse("1.10.0") > parse("1.9.9"));
        for wrong in ["", "{}", r#"{"tag_name": 3}"#, r#"{"tag_name": "new"}"#] {
            assert_eq!(version_in(wrong), None, "{wrong}");
        }
    }
}
