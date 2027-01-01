//! Pin all three artifacts together. Node hashes come from the official
//! SHASUMS256.txt. npm hashes are the published dist.integrity values.
use base64::{engine::general_purpose::STANDARD, Engine};
use sha2::{Digest, Sha256, Sha512};
use std::io::{self, Read};

const NODE: &str = "22.23.4";
const ADAPTER: &str = "2.18.0";
const CODEX: &str = "0.180.0";

pub(super) struct Release {
    pub version: String,
    pub assets: [Asset; 3],
}

pub(super) enum Payload {
    NodeExe,
    NodeTar,
    Adapter,
    Codex,
}

pub(super) struct Asset {
    pub url: String,
    pub payload: Payload,
    pub label: &'static str,
    checksum: &'static str,
}

impl Asset {
    pub fn verify(&self, mut reader: impl Read) -> Result<(), String> {
        let actual = match self.payload {
            Payload::NodeExe | Payload::NodeTar => {
                let mut hash = Sha256::new();
                io::copy(&mut reader, &mut hash).map_err(|e| e.to_string())?;
                format!("{:x}", hash.finalize())
            }
            _ => {
                let mut hash = Sha512::new();
                io::copy(&mut reader, &mut hash).map_err(|e| e.to_string())?;
                STANDARD.encode(hash.finalize())
            }
        };
        if actual != self.checksum {
            return Err(format!(
                "{} download failed its integrity check",
                self.label
            ));
        }
        Ok(())
    }
}

pub(super) fn release(os: &str, arch: &str) -> Result<Release, String> {
    let (target, node, cli) = match (os, arch) {
        ("linux", "x86_64") => ("linux-x64",
            "b8492284c76a54baf58d61668dd0e41ee0fc98adabf9503d30f05d08f55b4406",
            "J4NDVus5omTCK+onN+a8KFUcXmP2ddc3FB/FPikrGQfIU5eJyMZ/5gu5bvp49+9pbbvx2YwO6VDMqmT+arcyQg=="),
        ("linux", "aarch64") => ("linux-arm64",
            "f7a1e486dbc8b286847815b477d4fb5e9fb963ed4489c3e1588853d685f589f9",
            "8biBqj5XLrjfB1PKB5/WlZjKUGhQ8koRBVi5CIRwg97ZXlcd039vizJ3gOfr/3z/0sUaI+9Rx8GVEtS+fsQ5sA=="),
        ("macos", "x86_64") => ("darwin-x64",
            "efcc2b0db6f94bf53eddb038fe2b370277a042bd29e4f19b8f8e23598795b819",
            "ActayWiZ1sOVQCZkZEMFzRB5eEYi8Baiesav+QLZSkwjH8ZTPMRVVM/9mRkHRXv0LYdsjYrEr8okKSPNiqmHCA=="),
        ("macos", "aarch64") => ("darwin-arm64",
            "c9e1dbc748b33ed2d14f42445191ecaf14c56259c7a9a26d0042c49ec2b66428",
            "19IG8fNGmwNPqdkP9EusfDJKCP1iexr+WqpgUMSBD5fSstK25p4G+g4w43G1Mlu286PI+nFEDWyA1bjVSTxAJA=="),
        ("windows", "x86_64") => ("win32-x64",
            "dccc52de28d8df2ee22d2062424f8c563070d95d8ad70c54c4bf01d590dec14f",
            "d2lvL89PG2IqUOoF66EeGOUP9swhXcXDrjcEUqf0oEwa6jUWbGGpi6pnZWugr4UsqsHNcPgMlA5JnHINRH6g0Q=="),
        ("windows", "aarch64") => ("win32-arm64",
            "64d9f6e69b4703870e8cd30a3477127df8b683ea04feb03660e439396549042a",
            "Xgm/yL/aXoyP3AGMPKCGf7n0MK6svAjEr9KZCjodbGnhESTLEpxgw13Qotc4swycbqmRVLOTMvArq/jrVOFbcw=="),
        _ => return Err(format!("Managed Codex is unavailable for {os}/{arch}")),
    };
    let (path, payload) = if let Some(cpu) = target.strip_prefix("win32-") {
        (format!("win-{cpu}/node.exe"), Payload::NodeExe)
    } else {
        (format!("node-v{NODE}-{target}.tar.gz"), Payload::NodeTar)
    };
    Ok(Release {
        version: format!("{target}-{NODE}-{ADAPTER}-{CODEX}"),
        assets: [
            Asset { label:"Node.js", url: format!("https://nodejs.org/dist/v{NODE}/{path}"), payload, checksum: node },
            Asset { label:"Codex ACP", url: format!("https://registry.npmjs.org/@agentclientprotocol/codex-acp/-/codex-acp-{ADAPTER}.tgz"),
                payload: Payload::Adapter, checksum:"OXeyd7mG8ZOIGGiW+ZwoW6G6Exm1VC/+UH9gVGKa/PwH50fY4e3zTCccPgpFhYVDs1CbfC7cJIQTdE+M0FyPNg==" },
            Asset { label:"Codex CLI", url: format!("https://registry.npmjs.org/@openai/codex/-/codex-{CODEX}-{target}.tgz"),
                payload: Payload::Codex, checksum:cli },
        ],
    })
}
