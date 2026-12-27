//! Real-device checks built with CHOPPER_SCENARIO=physics. No mocked solver.
use super::*;
use crate::road::Roads;
use alloc::vec;
use chopper_world::World;
use chopper2_game::life::turbo::{Driver, RoadSolver};
use chopper2_render::life::{Form, Pose};

fn deploy(a: &mut Agent, at: V, vel: V) {
    *a = Agent::new();
    a.t = agent::LIFT + 1;
    a.grounded = 0;
    a.u = at.x / M;
    a.v = at.z / M;
    a.h = at.y / M + agent::EYE;
    a.body.hold = a.h;
    a.body.vel = [vel.x / SPEED, vel.z / SPEED, vel.y / SPEED];
    a.take_over();
}

fn advance(air: &mut Aircraft, g: &mut Game, n: u32, stick: Stick) {
    for _ in 0..n {
        air.fly(g, g.agent.t + 1, 0, Some(stick));
        if g.agent.deck >= agent::PLACE_CARRIER {
            break;
        }
    }
}
pub fn run(world: &World, g: &mut Game) {
    chopper2_game::life::turbo::check_driver(world, g.war.as_deref().unwrap(), alloc::boxed::Box::new(Roads::new()));
    crate::println!("test bus recovered, stopped and resumed its journey");
    g.set_war(None);
    let x = agent::HOME.0 as f32 * M;
    let z = agent::HOME.1 as f32 * M;
    let floor = V::new(x, ground(x, z), z);
    let down = Stick { height: -1., ..Default::default() };
    let rest = Stick::default();
    for sink in [2., 14., 42.] {
        chopper::combat::init(&mut g.m);
        deploy(&mut g.agent, floor + UP * 0.08, UP * (-sink));
        let mut air = Aircraft::new(world, Default::default());
        advance(&mut air, g, if sink < 3. { 90 } else { 4 }, down);
        let damage = g.player().damage;
        let a = &g.agent;
        crate::println!(
            "test touchdown {} m/s: damage {} grounded {} deck {} lift {:.3}",
            sink,
            damage,
            a.grounded,
            a.deck,
            (a.h - agent::EYE) * M - floor.y
        );
        if sink < 3. {
            assert!(a.grounded == 1 && damage == 0 && a.deck == 0);
        } else if sink < 20. {
            assert!(damage > 0 && a.deck == 0);
        } else {
            assert!(a.deck >= agent::PLACE_CARRIER);
        }
    }

    // Tilt, brake, hover and transit in the same calm air twice. One run
    // polls extra publications to model a variable presentation cadence.
    let mut reference = Agent::new();
    for read in [false, true] {
        chopper::combat::init(&mut g.m);
        deploy(&mut g.agent, floor + UP * 128., V::default());
        let mut air = Aircraft::new(world, Default::default());
        advance(&mut air, g, 120, rest);
        let drift = (centre(&g.agent) - floor - UP * (128. + HEIGHT)).length();
        air.profile(&g.agent);
        assert!(drift < 4., "hover drift {}", drift);
        for i in 0..420 {
            let stick = Stick { speed: 1., bank: if i >= 300 { 0.65 } else { 0. }, ..Default::default() };
            air.begin(g, 0, Some(stick));
            if read && i % 3 == 0 {
                air.b.world.read(&mut [BodyState::default(); 4]).unwrap();
            }
            air.fly(g, g.agent.t + 1, 0, Some(stick));
            if i == 299 {
                crate::println!("test cruise {:.2} knots", g.agent.speed * 160.);
                assert!((0.45..0.55).contains(&g.agent.speed));
            }
        }
        assert!(g.agent.roll > 0.22);
        advance(&mut air, g, 240, rest);
        assert!(g.agent.speed < 0.05);
        if read {
            assert!(reference == g.agent, "display affected flight");
        } else {
            reference = g.agent;
        }
    }

    // Turbulence must move a hovering airframe without defeating the assists.
    deploy(&mut g.agent, floor + UP * 128., V::default());
    g.set_air(flight::Air { strength: 0.7, from: 0.4, storm: 1. }, 1983);
    let mut storm = Aircraft::new(world, Default::default());
    advance(&mut storm, g, 180, rest);
    let drift = centre(&g.agent) - floor - UP * (128. + HEIGHT);
    crate::println!("test storm drift {:.1} m, height error {:.1} m", drift.length(), drift.y);
    assert!(drift.length() > 1. && drift.y.abs() < 40. && g.agent.grounded == 0);
    drop(storm);

    let d = Fleet::get().deck(agent::LIFT + 1);
    let ship = V::new(d.u * M, DECK_TOP * M, d.v * M);
    let v = (deck_at(agent::LIFT + 2, false).0 - deck_at(agent::LIFT + 1, false).0) * 60.;
    deploy(&mut g.agent, ship + UP * 25., v - UP * 1.5);
    let mut air = Aircraft::new(world, Default::default());
    advance(&mut air, g, 300, down);
    air.profile(&g.agent);
    assert_eq!(g.agent.deck, agent::ON_DECK);
    assert_eq!(g.player().damage, 0);
    advance(&mut air, g, 210, Stick { height: 1., ..rest });
    assert!(g.agent.deck == 0 && g.agent.grounded == 0);
    deploy(&mut g.agent, V::new(-32., 0.06, -32.), UP * (-2.));
    let mut air = Aircraft::new(world, Default::default());
    advance(&mut air, g, 10, down);
    assert!(g.agent.deck >= agent::PLACE_CARRIER, "ditching");

    // Put the wall beside the swept disc, then directly across a fast pass.
    for clip in [true, false] {
        chopper::combat::init(&mut g.m);
        deploy(&mut g.agent, floor + UP * 0.5, V::new(0., 0., if clip { 0. } else { 240. }));
        let p = floor + if clip { V::new(10., 0., 0.) } else { V::new(0., 0., 14.) };
        let mut scene = RoadScene::default();
        scene.buildings.push(Pose::new(Form::Barn, p, V::new(0., 0., 1.), 0));
        let mut air = Aircraft::new(world, scene);
        advance(&mut air, g, 12, down);
        let damage = g.player().damage;
        crate::println!("test building clip {} damage {} strikes {} deck {}", clip, damage, air.strikes, g.agent.deck);
        if clip {
            assert!(air.strikes == 1 && damage > 0 && g.agent.deck == 0);
        } else {
            assert!(g.agent.deck >= agent::PLACE_CARRIER);
        }
    }
    // Fly through the trunk of an actual forest tree at Turbo speed.
    use chopper_world::models;
    let trees = models::place_scenery(&world.island, ground);
    let tree = trees.iter().find(|v| v.model == models::scenery::TREE).unwrap();
    chopper::combat::init(&mut g.m);
    deploy(&mut g.agent, tree.pos + V::new(0., 2., -11.), V::new(0., 0., 240.));
    let mut air = Aircraft::new(world, Default::default());
    advance(&mut air, g, 10, rest);
    assert!(g.agent.deck >= agent::PLACE_CARRIER && air.impacts > 0, "tree strike");
    advance(&mut air, g, 1, rest);
    assert!(g.agent.grounded == 1 && g.player().damage == 0, "respawn");

    chopper::combat::init(&mut g.m);
    deploy(&mut g.agent, floor + UP * 0.3, V::new(0., 0., 30.));
    let mut air = Aircraft::new(world, Default::default());
    let car =
        Vehicle { id: 0, form: Form::Van, p: V::new(x, 0., z + 6.), dir: V::new(1., 0., 0.), velocity: V::default() };
    air.traffic(RoadFrame { vehicles: vec![car], ..Default::default() });
    advance(&mut air, g, 12, rest);
    assert_eq!(air.hits.len(), 1, "van impulse");
    let mut roads = Roads::new();
    let mut drivers: Vec<Driver> = (0..2)
        .map(|i| Driver {
            form: car.form,
            p: car.p + V::new(0., 0., i as f32 * 2.7),
            dir: car.dir,
            velocity: V::default(),
            target: V::default(),
            reset: false,
        })
        .collect();
    roads.drive(&mut drivers);
    roads.impact(air.hits[0]);
    for _ in 0..4 {
        roads.drive(&mut drivers);
    }
    crate::println!(
        "test traffic push {:.2}, second van {:.2}",
        drivers[0].p.z - car.p.z,
        drivers[1].p.z - car.p.z - 2.7
    );
    assert!(drivers[0].p.z > car.p.z && drivers[1].p.z > car.p.z + 2.8);
    // Drive the actual trial with stick inputs only, including its 60 Hz timer.
    let mut course = crate::play::course::Course::start(&mut g.agent);
    let mut air = Aircraft::new(world, Default::default());
    while !course.done {
        let (u, v) = course.gate().unwrap();
        let a = &g.agent;
        let error = chopper::math::wrap((u - a.u).atan2(v - a.v) - a.yaw);
        let bank = (error * 2.4 - a.roll * 1.5).clamp(-1., 1.);
        advance(&mut air, g, 1, Stick { speed: 1., bank, ..rest });
        course.tick(&g.agent);
    }
    course.report();
    assert!(course.gate().is_none(), "North Coast time limit");
    crate::println!("Rapier flight and traffic checks passed");
}
