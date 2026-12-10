# Towpath crossing

Run `cargo run -p engine --features nav --example navigation_town`. For the browser use `cargo xtask web-serve --example navigation_town --release`.

The orange walker follows the amber A* route. The other walkers share a reverse-Dijkstra field to the flag. The ladder joins the lower yard to the upper road. The road costs 1, grass costs 3 and mud costs 8. A closed gate blocks the physical collider and invalidates the path on the same simulation step.

| Key | Action |
| --- | --- |
| D | Close or open the gate. Closure waits for an occupied gate to clear. |
| F | Show or hide arrows pointing to the next flow-field cell. |
| P | Show or hide the leader’s current path. |
| R | Return all walkers to their starting cells. |

The scene derives its IntGrid collision layer, terrain IDs and directed ladder links from `testdata/navigation/town.txt`. Each search and field advance receives up to 32 expansion units per fixed tick. Character motion goes through the same kinematic collision controller as a game. A named ladder waits for authorization before the follower crosses it.

Run `cargo test --locked -p engine_nav --features agents --test agents -- --nocapture` for the 200-agent fixture. It builds one field in slices of at most 32 expansions, then runs 200 solid kinematic characters with local traffic separation for 40 fixed steps. The test prints p95 and maximum fixed-step time and compares position bits against the same SHA-256 on native and WASI.

![Towpath crossing with the gate closed and the detour highlighted](../../../../docs/screenshots/navigation-town.png)
