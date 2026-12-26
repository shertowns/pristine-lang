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
