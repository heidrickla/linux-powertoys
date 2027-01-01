//! Generate the narrow Deskflow 1.27 session contract from typed, validated values.
use std::{net::Ipv4Addr, path::Path};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Controller,
    Receiver,
}
impl Role {
    pub fn mode(self) -> &'static str {
        match self {
            Self::Controller => "server",
            Self::Receiver => "client",
        }
    }
    pub fn trust_file(self) -> &'static str {
        match self {
            Self::Controller => "trusted-clients",
            Self::Receiver => "trusted-servers",
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Left,
    Right,
    Above,
    Below,
}
impl Edge {
    fn names(self) -> (&'static str, &'static str) {
        match self {
            Self::Left => ("left", "right"),
            Self::Right => ("right", "left"),
            Self::Above => ("up", "down"),
            Self::Below => ("down", "up"),
        }
    }
}
fn name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 48
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        && s.as_bytes().last().is_some_and(u8::is_ascii_alphanumeric)
}
pub fn fingerprint(s: &str) -> Option<String> {
    let s = s.trim();
    if s.contains(':') && (s.split(':').count() != 32 || s.split(':').any(|s| s.len() != 2)) {
        return None;
    }
    let s = s.replace(':', "");
    (s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())).then(|| s.to_ascii_lowercase())
}
fn local_address(s: &str) -> Option<Ipv4Addr> {
    let address = s.trim().parse::<Ipv4Addr>().ok()?;
    // Only RFC1918 addresses in the initial supported LAN workflow.
    (address.is_private()
        && !address.is_broadcast()
        && address.octets()[3] != 0
        && address.octets()[3] != 255)
        .then_some(address)
}
pub struct Pair {
    pub role: Role,
    pub edge: Edge,
    pub own_name: String,
    pub peer_name: String,
    pub interface: Ipv4Addr,
    pub peer_address: Ipv4Addr,
    pub peer_fingerprint: String,
}
impl Pair {
    pub fn validate(
        role: Role,
        edge: Edge,
        own_name: &str,
        peer_name: &str,
        interface: &str,
        peer_address: &str,
        peer_fingerprint: &str,
    ) -> Result<Self, &'static str> {
        if !name(own_name) || !name(peer_name) || own_name.eq_ignore_ascii_case(peer_name) {
            return Err("Enter two distinct short computer names (letters, numbers and hyphens).");
        }
        let interface =
            local_address(interface).ok_or("Enter the local private IPv4 interface address.")?;
        let peer_address =
            local_address(peer_address).ok_or("Enter the peer's private IPv4 address.")?;
        if interface == peer_address {
            return Err("The computers must have different addresses.");
        }
        let peer_fingerprint = fingerprint(peer_fingerprint)
            .ok_or("Enter the peer's complete verified SHA-256 certificate fingerprint.")?;
        Ok(Self {
            role,
            edge,
            own_name: own_name.to_owned(),
            peer_name: peer_name.to_owned(),
            interface,
            peer_address,
            peer_fingerprint,
        })
    }
    pub fn settings(&self, dir: &Path) -> String {
        // The only path used by the caller is an app-created ASCII temporary directory.
        let here = &self.own_name;
        let there = &self.peer_name;
        format!(
            "[core]\ncomputerName={here}\ninterface={}\nport=24800\n\
            [computer_{here}]\nname={here}\n[computer_{there}]\nname={there}\n\
            [security]\ntlsEnabled=true\ncheckPeerFingerprints=true\ncertificate={}\n\
            [gui]\nstartCoreWithGui=false\ncloseToTray=false\n\
            [server]\nenableClipboard=false\nexternalConfig=true\nexternalConfigFile={}\n\
            [client]\nremoteHost={}\n[log]\nlevel=INFO\ntoFile=false\n",
            self.interface,
            dir.join("tls/deskflow.pem").display(),
            dir.join("layout.conf").display(),
            self.peer_address
        )
    }
    pub fn layout(&self) -> String {
        let (left, right) = self.edge.names();
        let (controller, receiver) = match self.role {
            Role::Controller => (&self.own_name, &self.peer_name),
            Role::Receiver => (&self.peer_name, &self.own_name),
        };
        format!(
            "section: links\n  {controller}:\n    {left} = {receiver}\n  {receiver}:\n    {right} = {controller}\nend\nsection: options\n  keystroke(Control+Alt+Escape) = switchToScreen({controller})\nend\n"
        )
    }
    pub fn trust(&self) -> String {
        format!("v2:sha256:{}\n", self.peer_fingerprint)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn pair(
        role: Role,
        edge: Edge,
        name: &str,
        peer: &str,
        interface: &str,
        host: &str,
        fp: &str,
    ) -> Result<Pair, &'static str> {
        Pair::validate(role, edge, name, peer, interface, host, fp)
    }
    #[test]
    fn reject_config_injection_and_public_addresses() {
        let fp = "ab".repeat(32);
        for bad in [
            "",
            "foo\n[security]",
            "name=bad",
            "-foo",
            "foo-",
            "foo bar",
            "foo_",
        ] {
            assert!(
                pair(
                    Role::Controller,
                    Edge::Right,
                    bad,
                    "other",
                    "192.168.1.10",
                    "192.168.1.11",
                    &fp
                )
                .is_err()
            );
        }
        for bad in [
            "0.0.0.0",
            "127.0.0.1",
            "8.8.8.8",
            "192.168.1.255",
            "192.168.1.10\nport=1",
            "example.com",
        ] {
            assert!(
                pair(
                    Role::Controller,
                    Edge::Right,
                    "here",
                    "there",
                    "192.168.1.10",
                    bad,
                    &fp
                )
                .is_err()
            );
        }
        assert!(
            pair(
                Role::Controller,
                Edge::Right,
                "here",
                "HERE",
                "192.168.1.10",
                "192.168.1.11",
                &fp
            )
            .is_err()
        );
        assert!(
            pair(
                Role::Controller,
                Edge::Right,
                "here",
                "there",
                "192.168.1.10",
                "192.168.1.10",
                &fp
            )
            .is_err()
        );
        assert!(fingerprint("ab:cd").is_none());
        assert!(fingerprint(&format!("{fp}\nother")).is_none());
    }
    #[test]
    fn generated_configs_enforce_pairing_and_local_return() {
        let fp = ["AB"; 32].join(":");
        let pair = pair(
            Role::Controller,
            Edge::Above,
            "here",
            "there",
            "192.168.1.10",
            "192.168.1.11",
            &fp,
        )
        .unwrap();
        let config = pair.settings(Path::new("/tmp/pt-fixture"));
        assert!(config.contains("tlsEnabled=true\ncheckPeerFingerprints=true"));
        assert!(config.contains("enableClipboard=false"));
        assert!(config.contains("startCoreWithGui=false"));
        assert!(config.contains("interface=192.168.1.10"));
        assert!(
            pair.layout()
                .contains("up = there\n  there:\n    down = here")
        );
        assert!(
            pair.layout()
                .contains("Control+Alt+Escape) = switchToScreen(here)")
        );
        assert_eq!(pair.trust(), format!("v2:sha256:{}\n", "ab".repeat(32)));
        assert_eq!(Role::Controller.trust_file(), "trusted-clients");
        assert_eq!(Role::Receiver.trust_file(), "trusted-servers");
        assert_eq!(Role::Controller.mode(), "server");
        assert_eq!(Role::Receiver.mode(), "client");
    }
}
