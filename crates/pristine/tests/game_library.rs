mod support;

use std::fmt::Write;
use support::{assert_ok, cli, luau_analyze, temp_project};

fn exercise(name: &str, dependencies: &str, source: &str) {
    let manifest = format!(
        "[crate]\nname='game'\nversion='1.0.0'\nrealm='shared'\n[dependencies]\n{dependencies}\n"
    );
    let project = temp_project(&manifest, source);
    let path = project.path();
    assert_ok(cli(
        "test",
        path,
        &["--json=v1", "--root-only", "--fail-empty"],
    ));
    for release in [false, true] {
        let flags = if release { &["--release"][..] } else { &[][..] };
        let code = assert_ok(cli("emit", path, flags));
        luau_analyze::check(name, &code);
        for opt in ["0", "1", "2"] {
            let mut args = vec![
                "--backend",
                "lune",
                "--optimize",
                opt,
                "--json=v1",
                "--root-only",
                "--fail-empty",
            ];
            args.extend_from_slice(flags);
            assert_ok(cli("test", path, &args));
        }
    }
}

// Compute all-pairs shortest lengths by relaxing intermediate vertices.
// This shares neither traversal order nor data structures with std/grid.
fn distance(walls: &[i32]) -> i32 {
    let mut distances = [[100; 9]; 9];
    for (i, row) in distances.iter_mut().enumerate() {
        for (j, d) in row.iter_mut().enumerate() {
            if walls.contains(&(i as i32)) || walls.contains(&(j as i32)) {
                continue;
            }
            let manhattan = (i / 3).abs_diff(j / 3) + (i % 3).abs_diff(j % 3);
            if manhattan <= 1 {
                *d = manhattan as i32;
            }
        }
    }
    for k in 0..9 {
        for i in 0..9 {
            for j in 0..9 {
                distances[i][j] = distances[i][j].min(distances[i][k] + distances[k][j]);
            }
        }
    }
    if distances[0][8] == 100 {
        -1
    } else {
        distances[0][8]
    }
}

#[test]
fn routes_match_all_128_obstacle_patterns_with_open_endpoints() {
    let mut source = String::from(
        r#"
use nav::{Grid, grid, paint, coords, path, walkable};
fn legal(g: Grid, a: int, b: int) -> bool {
    if let x = coords(g,a)[] {
        if let y = coords(g,b)[] {
            return abs(x.0 - y.0) + abs(x.1 - y.1) == 1
        }
    }
    false
}
pub fn solve(walls:Array<int>) -> int {
    if let initial = grid(3,3)[] {
        var g = initial
        assert paint(inout g, walls, true)
        match path(g,0,8,9) {
            Ok(route) => {
                var prev = -1
                for cell in route {
                    assert walkable(g,cell)
                    if prev >= 0 { assert legal(g,prev,cell) }
                    prev = cell
                }
                assert route.get(0) == Some(0) && prev == 8
                route.len() - 1
            },
            Err(msg) => { assert msg == "unreachable"; -1 },
        }
    } else { -2 }
}
test "all obstacle subsets" {
"#,
    );
    for mask in 0..128 {
        let walls: Vec<_> = (1..=7).filter(|i| (mask & (1 << (i - 1))) != 0).collect();
        writeln!(source, "  assert solve({walls:?}) == {}", distance(&walls)).unwrap();
    }
    source.push_str("}\n");
    exercise("grid_combinations", "nav={std='grid'}", &source);
}

#[test]
fn buffered_dash_crosses_the_target_once_and_stops_at_first_contact() {
    exercise(
        "buffered_dash",
        "keys={std='input'}\ngeo={std='geometry'}\nanim={std='motion'}\nability={std='cooldown'}\nclock={std='timers'}",
        r#"
use keys::{action, press, release, consume_press, digital};
use geo::{Vec2, rect, point_at, segment_rect};
use anim::cubic_out;
use ability::{charges, spend, wait_ms};
use clock::{timers, after, drain_due, pending};
pub fn contact(start:Vec2, finish:Vec2) -> Vec2 {
    let wall = rect((2.0,-0.5),(2.25,0.5))
    if let hit = segment_rect(start,finish,wall)[] { point_at(start,finish,hit.0) }
    else { finish }
}
test "tap, frame boundary, swept contact, cooldown" {
    var dash = action()
    assert press(inout dash,"Shift",false,10)
    assert release(inout dash,"Shift",15)
    if let pool = charges(1,100,0)[] {
        var energy = pool
        if let queue = timers(4,20)[] {
            var events = queue
            if consume_press(inout dash,20,10) && spend(inout energy,20) {
                assert after(inout events,100,7) == Some(1)
            }
            assert !consume_press(inout dash,20,10)
            let dir = digital(false,true,false,false)
            let finish = (dir.0 * 8.0 * cubic_out(0.5), 0.0)
            assert contact((0.0,0.0),finish) == (2.0,0.0)
            assert drain_due(inout events,119,1) == Some([]) && wait_ms(energy,119) == Some(1)
            assert drain_due(inout events,120,1) == Some([(1,120,7)])
            assert pending(events) == 0 && spend(inout energy,120)
        } else { assert false }
    } else { assert false }
}
"#,
    );
}
