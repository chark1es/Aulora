//! AWS Signature Version 4 for a request to `/` without a query.
use crate::{AwsCredentials, Secret};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use std::time::{SystemTime, UNIX_EPOCH};
use zeroize::Zeroizing;

pub(crate) struct Request<'a> {
    pub(crate) method: &'a str,
    pub(crate) host: &'a str,
    pub(crate) body: &'a [u8],
    pub(crate) region: &'a str,
    pub(crate) service: &'a str,
    pub(crate) time: SystemTime,
}

fn hmac(key: &[u8], data: &[u8]) -> Zeroizing<[u8; 32]> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC takes any key length");
    mac.update(data);
    Zeroizing::new(mac.finalize().into_bytes().into())
}

/// Adds the date, session token and authorization to `headers`, whose names
/// are lowercase. The HTTP client sends `host` itself.
pub(crate) fn sign(
    request: &Request<'_>,
    credentials: &AwsCredentials,
    headers: &mut Vec<(&'static str, Secret)>,
) {
    let stamp = timestamp(request.time);
    headers.push(("x-amz-date", stamp.as_str().into()));
    if let Some(token) = &credentials.session_token {
        headers.push(("x-amz-security-token", token.clone()));
    }
    let host = Secret::from(request.host);
    let mut signed: Vec<(&str, &Secret)> = headers.iter().map(|(name, v)| (*name, v)).collect();
    signed.push(("host", &host));
    signed.sort_by_key(|(name, _)| *name);
    let names: Vec<_> = signed.iter().map(|(name, _)| *name).collect();
    let names = names.join(";");

    let mut canonical = Sha256::new();
    canonical.update(format!("{}\n/\n\n", request.method));
    for (name, value) in &signed {
        canonical.update(name);
        canonical.update(":");
        canonical.update(value.expose().trim_ascii());
        canonical.update("\n");
    }
    canonical.update(format!(
        "\n{names}\n{}",
        hex::encode(Sha256::digest(request.body))
    ));

    let day = &stamp[..8];
    let scope = format!("{day}/{}/{}/aws4_request", request.region, request.service);
    let text = format!(
        "AWS4-HMAC-SHA256\n{stamp}\n{scope}\n{}",
        hex::encode(canonical.finalize())
    );
    let secret = [b"AWS4".as_slice(), credentials.secret_access_key.expose()].concat();
    let mut key = hmac(&Zeroizing::new(secret), day.as_bytes());
    for part in [request.region, request.service, "aws4_request"] {
        key = hmac(key.as_slice(), part.as_bytes());
    }
    let signature = hex::encode(hmac(key.as_slice(), text.as_bytes()).as_slice());
    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={names}, Signature={signature}",
        credentials.access_key_id
    );
    headers.push(("authorization", authorization.into()));
}

/// `YYYYMMDDTHHMMSSZ` in UTC.
fn timestamp(time: SystemTime) -> String {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    // Howard Hinnant's civil-from-days, in years that start on 1 March.
    let shifted = days + 719_468;
    let era = shifted / 146_097;
    let day_of_era = shifted % 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    let (hour, minute, second) = (rest / 3_600, rest / 60 % 60, rest % 60);
    format!("{year:04}{month:02}{day:02}T{hour:02}{minute:02}{second:02}Z")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const TOKEN: &str = "AQoDYXdzEPT//////////wEXAMPLEtc764bNrC9SAPBSM22wDOk4x4HIZ8j4FZTwdQWLWsKWHGBuFqwAeMicRXmxfpSPfIeoIYRqTflfKD8YUuwthAx7mSEI/qkPpKPi/kMcGdQrmGdeehM4IC1NtBmUpp2wUE8phUZampKsburEDy0KPkyQDYwT7WZ0wq5VSXDvp75YU9HFvlRd8Tx6q6fE8YQcHNVXAkiY9q6d+xo0rKwT38xVqr7ZD0u0iPPkUL64lIZbqBAz+scqKmlzm8FDrypNC9Yjc8fPOLn9FX9KSYvKTr4rvx3iSIlTJabIQwj2ICCR/oLxBA==";

    /// Cases from the AWS Signature Version 4 test suite, as published in
    /// awslabs/aws-c-auth under tests/aws-signing-test-suite/v4.
    #[test]
    fn matches_the_published_suite() {
        type Case<'a> = (
            &'a str,
            &'a [(&'static str, &'a str)],
            &'a str,
            Option<&'a str>,
            &'a str,
        );
        let cases: [Case<'_>; 5] = [
            // get-vanilla
            (
                "GET",
                &[],
                "",
                None,
                "SignedHeaders=host;x-amz-date, Signature=5fa00fa31553b73ebf1942676e86291e8372ff2a2260956d9b8aae1d763fbf31",
            ),
            // post-vanilla
            (
                "POST",
                &[],
                "",
                None,
                "SignedHeaders=host;x-amz-date, Signature=5da7c1a2acd57cee7505fc6676e4e544621c30862966e37dddb68e92efbe5d6b",
            ),
            // post-header-key-sort
            (
                "POST",
                &[("my-header1", "value1")],
                "",
                None,
                "SignedHeaders=host;my-header1;x-amz-date, Signature=c5410059b04c1ee005303aed430f6e6645f61f4dc9e1461ec8f8916fdf18852c",
            ),
            // post-x-www-form-urlencoded, which has a body
            (
                "POST",
                &[
                    ("content-type", "application/x-www-form-urlencoded"),
                    ("content-length", "13"),
                    (
                        "x-amz-content-sha256",
                        "9095672bbd1f56dfc5b65f3e153adc8731a4a654192329106275f4c7b24d0b6e",
                    ),
                ],
                "Param1=value1",
                None,
                "SignedHeaders=content-length;content-type;host;x-amz-content-sha256;x-amz-date, Signature=d3875051da38690788ef43de4db0d8f280229d82040bfac253562e56c3f20e0b",
            ),
            // post-sts-header-before
            (
                "POST",
                &[],
                "",
                Some(TOKEN),
                "SignedHeaders=host;x-amz-date;x-amz-security-token, Signature=85d96828115b5dc0cfc3bd16ad9e210dd772bbebba041836c64533a82be05ead",
            ),
        ];
        for (method, given, body, token, expected) in cases {
            let mut headers: Vec<_> = given.iter().map(|(n, v)| (*n, Secret::from(*v))).collect();
            sign(
                &Request {
                    method,
                    host: "example.amazonaws.com",
                    body: body.as_bytes(),
                    region: "us-east-1",
                    service: "service",
                    time: UNIX_EPOCH + Duration::from_secs(1_440_938_160),
                },
                &AwsCredentials {
                    access_key_id: "AKIDEXAMPLE".into(),
                    secret_access_key: "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY".into(),
                    session_token: token.map(Secret::from),
                },
                &mut headers,
            );
            let (name, value) = headers.last().unwrap();
            assert_eq!(*name, "authorization");
            assert_eq!(
                std::str::from_utf8(value.expose()).unwrap(),
                format!(
                    "AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20150830/us-east-1/service/aws4_request, {expected}"
                )
            );
        }
    }

    #[test]
    fn formats_calendar_edges() {
        for (seconds, expected) in [
            (0, "19700101T000000Z"),
            (951_782_399, "20000228T235959Z"),
            (951_782_400, "20000229T000000Z"),
            (1_798_761_599, "20261231T235959Z"),
            (1_835_395_200, "20280229T000000Z"),
        ] {
            assert_eq!(
                timestamp(UNIX_EPOCH + Duration::from_secs(seconds)),
                expected
            );
        }
    }
}
