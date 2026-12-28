//! Secrets that a client makes. The server keeps only what recognizes them, so each is shown
//! once. `random` has to be fit for secrets.

use aulora_api::{Id, bots, webhooks};

/// `bytes` in the alphabet that fits into an address, without padding.
fn base64url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut text = String::new();
    for three in bytes.chunks(3) {
        let one = |at: usize| u32::from(three.get(at).copied().unwrap_or(0));
        let bits = (one(0) << 16) | (one(1) << 8) | one(2);
        for place in 0..=three.len() {
            let at = (bits >> (18 - 6 * place)) & 63;
            text.push(char::from(ALPHABET[at as usize]));
        }
    }
    text
}

fn token(prefix: &str, random: &[u8; 32]) -> String {
    format!("{prefix}{}", base64url(random))
}

/// With which a bot's own program gets its sessions.
pub fn bot_token(random: &[u8; 32]) -> String {
    token(bots::TOKEN_PREFIX, random)
}

/// With which an AI client works on bots.
pub fn client_token(random: &[u8; 32]) -> String {
    token(bots::MCP_PREFIX, random)
}

pub fn webhook_token(random: &[u8; 32]) -> String {
    token(webhooks::TOKEN_PREFIX, random)
}

/// The address to give to the other program.
pub fn webhook_address(origin: &str, webhook: &Id, token: &str) -> String {
    webhooks::address(origin, webhook, token)
}

/// The code in the link of an invite.
pub fn invite_code(random: &[u8; 32]) -> String {
    random[..24]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub fn invite_link(origin: &str, code: &str) -> String {
    format!("{}/invite/{code}", origin.trim_end_matches('/'))
}

/// Tells Claude Code about this server, with one command.
pub fn claude_code(origin: &str, token: &str) -> String {
    let address = endpoint(origin);
    format!(
        "claude mcp add --transport http aulora {address} --header \"Authorization: Bearer {token}\""
    )
}

/// The same for the settings of other AI clients. Neither text has a character in it that JSON
/// would write in another way.
pub fn mcp_servers(origin: &str, token: &str) -> String {
    let address = endpoint(origin);
    format!(
        r#"{{
  "mcpServers": {{
    "aulora": {{
      "type": "http",
      "url": "{address}",
      "headers": {{ "Authorization": "Bearer {token}" }}
    }}
  }}
}}"#
    )
}

fn endpoint(origin: &str) -> String {
    format!("{}{}", origin.trim_end_matches('/'), bots::path::MCP)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_is_what_the_server_wants() {
        assert_eq!(base64url(b""), "");
        assert_eq!(base64url(b"f"), "Zg");
        assert_eq!(base64url(b"fo"), "Zm8");
        assert_eq!(base64url(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64url(&[0xfb, 0xff]), "-_8");
        for seed in [0, 7, 255] {
            let random = [seed; 32];
            assert!(bots::is_secret(&bot_token(&random), "abt_"));
            assert!(bots::is_secret(&client_token(&random), "amt_"));
            assert!(bots::is_secret(&webhook_token(&random), "awh_"));
            assert_eq!(invite_code(&random).len(), 48);
        }
        let link = invite_link("https://team.example/", "abc");
        assert_eq!(link, "https://team.example/invite/abc");
    }

    #[test]
    fn an_ai_client_gets_its_settings_ready_to_paste() {
        let command = claude_code("https://team.example/", "made-up");
        assert!(command.contains(" https://team.example/api/mcp --header"));
        let settings = mcp_servers("https://team.example", "made-up");
        let settings: serde_json::Value = serde_json::from_str(&settings).unwrap();
        let server = &settings["mcpServers"]["aulora"];
        assert_eq!(server["url"], "https://team.example/api/mcp");
        assert_eq!(server["headers"]["Authorization"], "Bearer made-up");
    }
}
