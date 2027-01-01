// Exercise the production config generator from an isolated backend fixture.
#[path = "../../src/mouse_pair.rs"]
mod mouse_pair;
use mouse_pair::{Edge, Pair, Role};
use std::{env, fs, path::Path};

fn main() {
    let a: Vec<_> = env::args().collect();
    assert_eq!(a.len(), 4);
    let dir = Path::new(&a[1]);
    let pair_a = Pair::validate(
        Role::Controller,
        Edge::Right,
        "fixture-a",
        "fixture-b",
        "10.254.254.10",
        "10.254.254.11",
        &a[3],
    )
    .unwrap();
    let pair_b = Pair::validate(
        Role::Receiver,
        Edge::Right,
        "fixture-b",
        "fixture-a",
        "10.254.254.11",
        "10.254.254.10",
        &a[2],
    )
    .unwrap();
    for (peer, p) in [("a", pair_a), ("b", pair_b)] {
        let root = dir.join(peer);
        // Debug logs are fixture-only, never enabled in the normal app.
        fs::write(
            root.join("settings.conf"),
            p.settings(&root).replace("level=INFO", "level=DEBUG"),
        )
        .unwrap();
        fs::write(root.join("layout.conf"), p.layout()).unwrap();
        fs::write(root.join("tls").join(p.role.trust_file()), p.trust()).unwrap();
        assert!(matches!(p.role.mode(), "server" | "client"));
    }
}
