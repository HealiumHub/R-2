use r2_core::DomainError;
use regex::Regex;

/// Finding emitted when a secret or canary token is detected (FR-24, NFR-03, §10.5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecretFinding {
    pub kind: String,
    pub snippet: String,
}

pub struct SecretScanner {
    patterns: Vec<(&'static str, Regex)>,
    canaries: Vec<String>,
}

impl Default for SecretScanner {
    fn default() -> Self {
        Self::new(vec![])
    }
}

impl SecretScanner {
    pub fn new(canaries: Vec<String>) -> Self {
        let raw_patterns: Vec<(&'static str, &'static str)> = vec![
            ("openai_api_key", r"sk-[A-Za-z0-9_-]{20,}"),
            ("anthropic_api_key", r"sk-ant-[A-Za-z0-9_-]{20,}"),
            ("github_pat", r"(ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{20,}"),
            ("aws_access_key", r"AKIA[0-9A-Z]{16}"),
            (
                "private_key_pem",
                r"-----BEGIN (RSA |EC |OPENSSH )?PRIVATE KEY-----",
            ),
            (
                "bearer_token",
                r"(?i)authorization:\s*bearer\s+[A-Za-z0-9._-]{16,}",
            ),
        ];
        let patterns = raw_patterns
            .into_iter()
            .map(|(name, pat)| (name, Regex::new(pat).expect("valid static secret regex")))
            .collect();
        Self { patterns, canaries }
    }

    pub fn scan(&self, input: &str) -> Vec<SecretFinding> {
        let mut findings = Vec::new();
        for canary in &self.canaries {
            if !canary.is_empty() && input.contains(canary) {
                findings.push(SecretFinding {
                    kind: "canary_secret".into(),
                    snippet: "[REDACTED_CANARY]".into(),
                });
            }
        }
        for (kind, re) in &self.patterns {
            if re.is_match(input) {
                findings.push(SecretFinding {
                    kind: (*kind).to_string(),
                    snippet: format!("[REDACTED_{}]", kind.to_ascii_uppercase()),
                });
            }
        }
        findings
    }

    pub fn assert_clean(&self, input: &str, context: &str) -> Result<(), DomainError> {
        let findings = self.scan(input);
        if findings.is_empty() {
            Ok(())
        } else {
            let kinds: Vec<&str> = findings.iter().map(|f| f.kind.as_str()).collect();
            Err(DomainError::SecurityViolation(format!(
                "secret/canary material detected in {context}: {kinds:?} (FR-24/NFR-03)"
            )))
        }
    }

    pub fn redact(&self, input: &str) -> String {
        let mut out = input.to_string();
        for canary in &self.canaries {
            if !canary.is_empty() {
                out = out.replace(canary, "[REDACTED_CANARY]");
            }
        }
        for (kind, re) in &self.patterns {
            let tag = format!("[REDACTED_{}]", kind.to_ascii_uppercase());
            out = re.replace_all(&out, tag.as_str()).to_string();
        }
        out
    }
}
