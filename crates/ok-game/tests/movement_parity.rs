use ok_game::movement::{max_speed, position_tile, Ground, Health, Pose, Route, Steering};
use ok_game::navigation::Point;

fn point(text: &str) -> Option<Point> {
    if text == "-" {
        return None;
    }
    let (x, z) = text.split_once(',').unwrap();
    Some((x.parse().unwrap(), z.parse().unwrap()))
}

fn floats<const N: usize>(text: &str) -> [f32; N] {
    text.split(',')
        .map(|v| v.parse::<f32>().unwrap())
        .collect::<Vec<_>>()
        .try_into()
        .unwrap()
}

#[test]
fn positions_facings_and_stop_ticks_match_java() {
    let mut differences = Vec::new();
    for line in include_str!("fixtures/movement.trace").lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<_> = line.split('|').collect();
        let name = fields[0];
        let base_speed: f32 = fields[1].parse().unwrap();
        let health = if fields[2] == "-" {
            None
        } else {
            let (current, maximum) = fields[2].split_once(',').unwrap();
            Some(Health {
                current: current.parse().unwrap(),
                maximum: maximum.parse().unwrap(),
            })
        };
        let (worker, flying) = (fields[3] == "worker", fields[3] == "flyer");
        let [x, z, rotation] = floats(fields[5]);
        let mut pose = Pose {
            position: [x, z],
            rotation,
        };
        let route = Route {
            target: point(fields[6]).unwrap(),
            face: point(fields[7]),
            waypoints: if fields[8] == "-" {
                Vec::new()
            } else {
                fields[8].split(';').map(floats::<2>).collect()
            },
        };
        let ticks: Vec<usize> = fields[9].split(',').map(|v| v.parse().unwrap()).collect();
        let expected: Vec<_> = fields[10].split(';').collect();
        assert_eq!(ticks.len(), expected.len(), "{name}: malformed trace");

        let mut steering = Steering::new(&route, base_speed);
        let mut stopped = 0;
        for tick in 1..=*ticks.last().unwrap() {
            if stopped == 0 {
                let x = position_tile(pose.position).map(|(x, _)| x);
                let ground = match (fields[4], x) {
                    ("water", _) | ("bands", Some(3..=5)) => Ground::Water,
                    ("lava", _) | ("bands", Some(6..=8)) => Ground::Lava,
                    _ => Ground::Land,
                };
                let speed = max_speed(base_speed, health, worker, flying, ground);
                if !steering
                    .as_mut()
                    .is_some_and(|s| s.step(&mut pose, speed, 1.0 / 60.0))
                {
                    stopped = tick;
                }
            }
            let Ok(i) = ticks.binary_search(&tick) else {
                continue;
            };
            let (sample, stop_tick) = expected[i].rsplit_once(',').unwrap();
            let actual = [pose.position[0], pose.position[1], pose.rotation];
            let expected_sample: [f32; 3] = floats(sample);
            if stopped != stop_tick.parse::<usize>().unwrap()
                || !actual
                    .iter()
                    .zip(expected_sample)
                    .all(|(a, b)| (a - b).abs() <= 0.00002)
            {
                differences.push(format!(
                    "{name} tick {tick}: Rust {actual:?},{stopped}; Java {}",
                    expected[i]
                ));
            }
        }
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}
