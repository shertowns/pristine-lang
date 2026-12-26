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

#[test]
fn damage_matches_wide_integer_arithmetic_and_expiring_armor() {
    let mut source = String::from(
        r#"
use combat::{Health, health, strike, hp, shield, incoming, hp_lost, defeated};
use aura::{Effects, effects, apply_effect, stacks, advance_effects};
pub fn hit(h: inout Health, buffs: Effects, raw:int) -> int {
    let resistance = min(4,stacks(buffs,"armor")) * 2500
    let report = strike(inout h,raw,0,resistance)
    if let d = report[] {
        assert defeated(d) == (hp(h) == 0)
        hp_lost(d)
    } else { -1 }
}
test "armor expires before this tick's impact" {
    if let start = health(100,25)[] {
        if let begin = effects(2,0)[] {
            var h = start
            var buffs = begin
            assert apply_effect(inout buffs,"armor",3,4,50) == Some(3)
            assert advance_effects(inout buffs,49) == Some([])
            assert hit(inout h,buffs,80) == 0 && shield(h) == 5
            assert advance_effects(inout buffs,50) == Some([("armor",3,50)])
            assert hit(inout h,buffs,80) == 75
            assert hit(inout h,buffs,80) == 25 && hit(inout h,buffs,80) == -1
            assert hp(start) == 100 && shield(start) == 25
        } else { assert false }
    } else { assert false }
}
test "wide arithmetic" {
"#,
    );
    let high = pristine::MAX_INT;
    for raw in [
        0,
        1,
        3,
        9999,
        10000,
        10001,
        high / 2,
        high - 9999,
        high - 1,
        high,
    ] {
        for armor in [0, 1, 9999, high] {
            for bps in [0, 1, 2499, 3333, 4000, 5000, 6667, 9999, 10000] {
                let remainder = i128::from((raw - armor).max(0));
                let effective = remainder - (remainder * bps / 10_000);
                writeln!(
                    source,
                    "  assert incoming({raw},{armor},{bps}) == Some({effective})"
                )
                .unwrap();
            }
        }
    }
    source.push_str("}\n");
    exercise(
        "integer_combat",
        "combat={std='combat'}\naura={std='effects'}",
        &source,
    );
}

// A quadratic in relative coordinates is an independent oracle for the
// library's cross-product computation. Integer discriminants include tangencies.
fn contact_time(p: [i64; 3], v: [i64; 3], radius: i64) -> f64 {
    let dot = |a: [i64; 3], b: [i64; 3]| a.into_iter().zip(b).map(|(x, y)| x * y).sum::<i64>();
    let a = dot(v, v);
    let b = dot(p, v);
    let c = dot(p, p) - radius * radius;
    if c <= 0 {
        return 0.0;
    }
    let discriminant = b * b - a * c;
    if a == 0 || b >= 0 || discriminant < 0 {
        return -1.0;
    }
    let time = (-(b as f64) - (discriminant as f64).sqrt()) / a as f64;
    if time <= 1.0 {
        time
    } else {
        -1.0
    }
}

#[test]
fn moving_spheres_match_independent_contact_times_on_both_runtimes() {
    let mut source = String::from(
        r#"
use shot::sweep_spheres;
type I3 = (int,int,int)
fn vec(x:I3) -> Vector3 { Engine.vector(to_number(x.0),to_number(x.1),to_number(x.2)) }
pub fn agrees(p:I3, v:I3, r:int, expected:number) -> bool {
    let b0 = Engine.vector(30.0,-20.0,12.0)
    let b1 = Engine.vector(32.0,-19.0,11.0)
    let a0 = Engine.add(b0,vec(p))
    let a1 = Engine.add(b1,Engine.add(vec(p),vec(v)))
    match sweep_spheres(a0,a1,b0,b1,to_number(r)) {
        Some(t) => expected >= 0.0 && abs(t - expected) < 1e-10,
        None => expected < 0.0,
    }
}
test "contacts in a moving frame" {
"#,
    );
    for p in [
        [-8, 0, 0],
        [-8, 2, 0],
        [0, 0, 0],
        [5, 4, -3],
        [3, 4, 0],
        [2, 2, 2],
        [-9, -9, 3],
        [2, 3, -4],
    ] {
        for v in [
            [0, 0, 0],
            [12, 0, 0],
            [8, 0, 0],
            [-10, -8, 6],
            [-4, -3, -5],
            [12, 12, 0],
            [-1, -5, 9],
        ] {
            for r in [0, 1, 2, 3, 5] {
                let t = contact_time(p, v, r);
                writeln!(
                    source,
                    "  assert agrees(({},{},{}),({},{},{}),{r},{t:.16})",
                    p[0], p[1], p[2], v[0], v[1], v[2]
                )
                .unwrap();
            }
        }
    }
    source.push_str("}\n");
    exercise("swept_contacts", "shot={std='projectiles'}", &source);
}

#[test]
fn reordered_inputs_reconcile_with_server_denial_and_a_fresh_snapshot() {
    let mut source = String::from(
        r#"
use net::{Inbox, inbox, acknowledged, prediction, enqueue, resend, receive_command, reconcile, unconfirmed};
use net::{insert_sample, history, sample_at};
use geo::{Vec2, point_at};

fn predict(x:int, command:int) -> int { x*10+command }
fn accepted(x:int, command:int) -> int { if command == 2 { x } else { predict(x,command) } }

fn transmit(q: inout Inbox, id:int, old:int, command:int) -> int {
    let prior = acknowledged(q)
    let reply = receive_command(inout q,7,id,old,command,accepted)
    match reply {
        Ok(next) => { assert id == prior+1 && acknowledged(q) == id; next },
        Err(code) => {
            assert acknowledged(q) == prior
            assert code == (if id <= prior { "stale" } else { "gap" })
            old
        },
    }
}
pub fn round_trip(order:Array<int>) -> bool {
    if let start = prediction<int>(7,4)[] {
        var p = start
        for i in range(1,5) { assert enqueue(inout p,i) == Some(i) }
        if let empty = inbox(7)[] {
            var q = empty
            var state = 0
            var tick = 0
            for id in order {
                state = transmit(inout q,id,state,id)
                tick = tick+1
                let ack = acknowledged(q)
                let reply = reconcile(inout p,(7,tick,ack),state,predict)
                assert reply == (if ack < 2 { Some(1234) } else { Some(134) })
            }
            for item in resend(p,4) {
                state = transmit(inout q,item.0,state,item.1)
            }
            let response = reconcile(inout p,(7,tick+2,acknowledged(q)),state,predict)
            let final = p
            assert reconcile(inout p,(7,tick+1,4),999,predict) == None && final == p
            return state == 134 && response == Some(state) && unconfirmed(p) == 0
        }
    }
    false
}
pub fn interpolate() -> Option<Vec2> {
    var track = history<Vec2>()
    assert insert_sample(inout track,50,(10.0,5.0),2)
    assert insert_sample(inout track,10,(2.0,1.0),2)
    sample_at(track,20,point_at)
}
test "every delivery order followed by one retry" {
    assert interpolate() == Some((4.0,2.0))
"#,
    );
    let mut permutations = 0;
    for a in 1..=4 {
        for b in 1..=4 {
            for c in 1..=4 {
                if a != b && b != c && a != c {
                    let d = 10 - (a + b + c);
                    writeln!(source, "  assert round_trip([{a},{b},{c},{d},{a},{d}])").unwrap();
                    permutations += 1;
                }
            }
        }
    }
    assert_eq!(permutations, 24);
    source.push_str("}\n");
    exercise(
        "command_permutations",
        "net={std='netcode'}\ngeo={std='geometry'}",
        &source,
    );
}

#[test]
fn streamed_prop_chunks_match_the_whole_map_and_radius_queries_match_linear_search() {
    let source = r#"
use terrain::{Cell, scatter, terrain, heightmap};
use nearby::{PointIndex, point_index, within, closest};
use geo::{Vec2, nearest};
fn positions(points:Array<Cell>) -> Array<Vec2> {
    var out:Array<Vec2> = []
    for p in points { out = out.push((to_number(p.0),to_number(p.1))) }
    out
}
pub fn check(p: PointIndex, points: Array<Vec2>, at: Vec2, radius: number) -> bool {
    var want:Array<int> = []
    var i = 0
    for v in points {
        let x = v.0 - at.0
        let y = v.1 - at.1
        if x*x+y*y <= radius*radius { want = want.push(i) }
        i = i+1
    }
    within(p,at,radius,1000) == Ok(want) && closest(p,at,radius,1000) == Ok(nearest(at,points,radius))
}
pub fn generated(seed:u32) -> bool {
    let east = scatter(seed,(0,-8),(8,16),0.7)[] ?? []
    let west = scatter(seed,(-8,-8),(8,16),0.7)[] ?? []
    let all = scatter(seed,(-8,-8),(16,16),0.7)[] ?? []
    if west.len() == 0 || east.len() == 0 || west.len() + east.len() != all.len() {return false}
    var expected:Set<Cell> = Set.new()
    for cell in all {expected=expected.insert(cell)}
    for cell in east.concat(west) {
        if !expected.contains(cell) { return false }
        expected = expected.remove(cell)
    }
    let coords = positions(all)
    for size in [1.0,2.5,50.0] {
        if let index = point_index(coords,size)[] {
            for center in [(0.0,0.0),(-2.0,1.0),(2.5,1.5)] {
                for radius in [0.0,2.5,5.0,10.0] {
                    if !check(index,coords,center,radius) {return false}
                }
            }
        } else { return false }
    }
    expected.len() == 0
}
test "seams at zero, opposite generation order and three cell widths" {
    assert generated(7) && generated(0xffffffff)
    if let w = terrain(7,8,4)[] {
        let top = heightmap(w,(-2,-2),(4,2))[] ?? []
        let bottom = heightmap(w,(-2,0),(4,2))[] ?? []
        assert heightmap(w,(-2,-2),(4,4)) == Some(top.concat(bottom))
    } else { assert false }
}
test "rounded decimal distances on both sides of bucket boundaries" {
    var points:Array<Vec2> = [(1e-17,0.0),(-1e-17,0.0)]
    for i in range(-16,17) {
        let x = to_number(i)/10.0
        points = points.push((x,0.0)).push((x-2e-16,0.0)).push((x+2e-16,0.0))
    }
    for width in [0.1,0.2,0.5] {
        if let index = point_index(points,width)[] {
            for i in range(-10,11) {
                let center = (to_number(i)/10.0,0.0)
                for radius in [0.0,0.1,0.5,1.0] { assert check(index,points,center,radius) }
            }
        } else { assert false }
    }
}
"#;
    exercise(
        "prop_chunks",
        "terrain={std='worldgen'}\nnearby={std='proximity'}\ngeo={std='geometry'}",
        source,
    );
}

#[test]
fn hud_uses_linear_light_and_every_occupied_pixel_selects_its_slot() {
    let mut source = String::from(
        r##"
use screen::{viewport,inset,layout_grid,slot,slot_at,bounds,position_px,size_px,visible_rows};
use colors::{from_hex,color3,contrast,contrasting_text,blend_rgb};
use actor::{health,hp,max_hp,strike};

pub fn hud() -> Option<(UDim2,UDim2,Color3,Color3)> {
    option {
        let safe = inset(viewport(340,48)[],10,4,10,4)[]
        let tile = slot(layout_grid(safe,5,1,5,0)[],3,0)[]
        var state = health(100,5)[]
        let hit = strike(inout state,55,0,0)[]
        let c = blend_rgb(from_hex("#FF0000")[],from_hex("#0000ff")[],hp(state)/max(1,max_hp(state)))
        let label = contrasting_text(c)
        assert contrast(c,label) >= 4.5;
        (position_px(tile),size_px(tile),color3(c),color3(label))
    }
}
pub fn pixels(w: int, columns: int, gap: int) -> Array<int> {
    let frame = viewport(w+5,3)
    var out: Array<int> = []
    if let g = layout_grid(inset(frame[],2,1,3,1)[],columns,1,gap,0)[] {
        for x in range(1,w+3) {
            if let cell = slot_at(g,x,1)[] {
                let b = option { bounds(slot(g,cell.0,cell.1)[]) }
                if let r = b[] { assert x >= r.0 && x < r.0+r.2 && r.1 == 1 && r.3 == 1 }
                assert b != None && slot_at(g,x,2) == None
                out = out.push(cell.0)
            } else { out = out.push(-1) }
        }
    }
    out
}
pub fn rows(scroll: int, view: int, overscan: int) -> bool {
    if let r = visible_rows(9,4,2,scroll,view,overscan)[] {
        for i in range(0,9) {
            let overlaps = i*6 < scroll+view+6*overscan && i*6+4 > scroll-6*overscan
            if (i >= r.0 && i < r.1) != overlaps { return false }
        }
        true
    } else { false }
}
test "health panel after damage" {
    let expected = (Engine.px(205,4),Engine.px(60,40),Engine.rgb(188,0,188),Engine.rgb(255,255,255))
    assert hud() == Some(expected)
    for scroll in range(0,80) {
        for height in range(1,14) {
            for pad in [0,1,3] { assert rows(scroll,height,pad) }
        }
    }
}
test "hit testing agrees with independent rasterization" {
"##,
    );
    // Allocate remaining pixels round-robin. Paint each column and leave
    // both exterior pixels and every gutter empty.
    for width in 1_usize..=16 {
        for count in 1..=5 {
            for gap in 0..=3 {
                let mut expected = Vec::new();
                let required = count + (count - 1) * gap;
                if width >= required {
                    let mut spans = vec![1; count];
                    for i in 0..width - required {
                        spans[i % count] += 1;
                    }
                    expected.push(-1);
                    for (i, n) in spans.into_iter().enumerate() {
                        if i > 0 {
                            expected.extend(vec![-1; gap]);
                        }
                        expected.extend(vec![i as i32; n]);
                    }
                    expected.push(-1);
                }
                writeln!(
                    source,
                    "  assert pixels({width},{count},{gap}) == {expected:?}"
                )
                .unwrap();
            }
        }
    }
    source.push_str("}\n");
    exercise(
        "hud",
        "screen={std='layout'}\ncolors={std='palette'}\nactor={std='combat'}",
        &source,
    );
}

#[test]
fn weighted_routes_agree_with_all_pairs_costs_and_only_use_actual_edges() {
    let mut source = String::from(
        r#"
use roads::{Graph,Edge,graph,distances,route,full_budget};

fn cost_of(edges:Array<Edge>, nodes:Array<int>) -> int {
    var total = 0
    var prev = -1
    var seen:Set<int> = Set.new()
    for node in nodes {
        if seen.contains(node) { return -1 }
        seen = seen.insert(node)
        if prev >= 0 {
            var step = -1
            for edge in edges {
                if edge.0 == prev && edge.1 == node && (step < 0 || step > edge.2) {
                    step = edge.2
                }
            }
            if step < 0 { return -1 }
            total = total+step
        }
        prev = node
    }
    total
}

fn valid_path(g:Graph, edges:Array<Edge>, a:int, b:int, cost:int) -> bool {
    match route(g,a,b,full_budget(g)) {
        Err(why) => cost == -1 && why == "unreachable",
        Ok(pair) => {
            let path = pair.1
            cost >= 0 && pair.0 == cost && path.get(0) == Some(a) &&
                path.get(path.len()-1) == Some(b) && cost_of(edges,path) == cost
        },
    }
}

pub fn agrees(edges:Array<Edge>, expected:Array<Array<int>>) -> bool {
    if let g = graph(expected.len(),edges)[] {
        for a in range(0,expected.len()) {
            let row = expected[a] ?? []
            if distances(g,[a],full_budget(g)) != Ok(row) { return false }
            for b in range(0,row.len()) {
                if !valid_path(g,edges,a,b,row[b] ?? -2) { return false }
            }
        }
        true
    } else { false }
}

test "all ordered routes in directed multigraphs" {
"#,
    );
    // Floyd-Warshall on a matrix, independent of the queue, adjacency
    // representation and parent links used by the package.
    let mut random = 0x7d69_ace4_u32;
    let mut next = || {
        random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        random >> 12
    };
    for count in 0..48 {
        const N: usize = 5;
        let mut costs = [[1000; N]; N];
        for (i, row) in costs.iter_mut().enumerate() {
            row[i] = 0;
        }
        let mut edges = Vec::new();
        for _ in 0..count % 24 {
            let a = next() as usize % N;
            let b = next() as usize % N;
            let cost = next() as i32 % 8;
            edges.push((a, b, cost));
            costs[a][b] = costs[a][b].min(cost);
        }
        for k in 0..N {
            for i in 0..N {
                for j in 0..N {
                    costs[i][j] = costs[i][j].min(costs[i][k] + costs[k][j]);
                }
            }
        }
        let expected = costs.map(|row| row.map(|d| if d == 1000 { -1 } else { d }));
        writeln!(source, "  assert agrees({edges:?},{expected:?})").unwrap();
    }
    source.push_str("}\n");
    exercise("weighted_routes", "roads={std='graph'}", &source);
}
