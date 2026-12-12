//! End-to-end multiplayer test over real TCP sockets (loopback): a server
//! thread and several clients exchanging the actual protocol.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use kbx_net::protocol::ServerMsg;
use kbx_net::{Client, ClientMsg, Server};
use kbx_voxel::World;
use kbx_voxel::block::{AIR, BRICK, SAND};
use kbx_voxel::persist::decode_column;

const T: Duration = Duration::from_secs(10);

/// Polls `c` until `f` returns Some, or fails after the timeout.
fn wait<R>(c: &mut Client, what: &str, mut f: impl FnMut(&ServerMsg) -> Option<R>) -> R {
    let start = Instant::now();
    while start.elapsed() < T {
        for m in c.poll() {
            if let Some(r) = f(&m) {
                return r;
            }
        }
        c.flush();
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("timed out waiting for {what}");
}

#[test]
fn two_players_share_a_world() {
    let world = World::new(42, 2, None);
    let mut server = Server::bind("127.0.0.1:0", world, 0.25).expect("bind");
    let addr = server.local_addr().unwrap().to_string();
    let spawn = server.spawn;
    // A creature on the grass next to the spawn point.
    let mob = (0..40)
        .find_map(|k| {
            let (x, z) = (spawn[0] as i32 + 2 + k % 5, spawn[2] as i32 + k / 5);
            let world = &server.world;
            server.herd.spawn_at(world, x, z)
        })
        .expect("grass near the spawn");
    let stop = Arc::new(AtomicBool::new(false));
    let stop2 = Arc::clone(&stop);
    let handle = std::thread::spawn(move || {
        while !stop2.load(Ordering::Relaxed) {
            server.tick(0.05);
            std::thread::sleep(Duration::from_millis(5));
        }
        server
    });

    // Join: both get the same seed; A hears about B.
    let mut a = Client::connect(&addr, "Ana", 4, [0; 5], T).expect("Ana connects");
    let mut b = Client::connect(&addr, "Beto", 4, [1, 2, 3, 4, 1], T).expect("Beto connects");
    assert_eq!((a.seed, b.seed), (42, 42));
    assert_ne!(a.id, b.id);
    let bid = b.id;
    wait(&mut a, "Join(Beto)", |m| {
        matches!(m, ServerMsg::Join { id, name, look } if *id == bid && name == "Beto" && *look == [1, 2, 3, 4, 1]).then_some(())
    });

    // A sees the creature, hits it (within reach), and the server confirms:
    // the creature is flagged as chirping.
    let mob_pos = wait(&mut a, "creature", |m| match m {
        ServerMsg::Mobs(list) => list.iter().find(|e| e.0 == mob).map(|e| e.2),
        _ => None,
    });
    let eye = [spawn[0], spawn[1] + 1.62, spawn[2]];
    let dir = [
        mob_pos[0] - eye[0],
        mob_pos[1] + 0.45 - eye[1],
        mob_pos[2] - eye[2],
    ];
    a.send(&ClientMsg::Hit { mob, dir });
    a.flush();
    wait(&mut a, "hit confirmed", |m| match m {
        ServerMsg::Mobs(list) => list
            .iter()
            .any(|e| e.0 == mob && e.4 & 1 != 0)
            .then_some(()),
        _ => None,
    });

    // Duplicate names are refused.
    let dup = Client::connect(&addr, "Ana", 4, [0; 5], T);
    assert!(
        matches!(dup, Err(ref e) if e.contains("already in use")),
        "{:?}",
        dup.err()
    );

    // A moves next to a spot high in the air and places a brick there:
    // B receives the authoritative change.
    let target = [spawn[0] as i32, 120, spawn[2] as i32];
    a.send(&ClientMsg::State {
        pos: [spawn[0], 117.0, spawn[2]],
        yaw: 0.0,
        pitch: 0.0,
    });
    a.flush();
    std::thread::sleep(Duration::from_millis(100));
    a.send(&ClientMsg::Edit {
        pos: target,
        block: BRICK,
    });
    a.flush();
    wait(&mut b, "brick change", |m| match m {
        ServerMsg::Blocks(list) => list
            .iter()
            .any(|&(p, blk)| p == target && blk == BRICK)
            .then_some(()),
        _ => None,
    });

    // Sand placed on nothing falls: B is told to show it, and where it ends.
    let sand = [target[0] + 2, 119, target[2]];
    a.send(&ClientMsg::Edit {
        pos: sand,
        block: SAND,
    });
    a.flush();
    let mut shown = false;
    let end = wait(&mut b, "sand to land", |m| match m {
        ServerMsg::Falls(list) => {
            shown |= list.contains(&(sand, SAND));
            None
        }
        ServerMsg::Blocks(list) => list
            .iter()
            .find(|&&(p, b)| b == SAND && p[1] < 119)
            .map(|c| c.0),
        _ => None,
    });
    assert!(
        shown && end[0] == sand[0] && end[2] == sand[2] && end[1] < 100,
        "{end:?}, shown: {shown}"
    );

    // An edit out of reach is refused, and A gets a correction.
    let far = [target[0] + 300, 60, target[2]];
    a.send(&ClientMsg::Edit {
        pos: far,
        block: BRICK,
    });
    a.flush();
    wait(&mut a, "correction", |m| match m {
        ServerMsg::Blocks(list) => list
            .iter()
            .any(|&(p, blk)| p == far && blk == AIR)
            .then_some(()),
        _ => None,
    });

    // B sees A's position.
    let aid = a.id;
    wait(&mut b, "A's position", |m| match m {
        ServerMsg::Players(list) => list
            .iter()
            .any(|&(id, p, _, _)| id == aid && (p[1] - 117.0).abs() < 0.01)
            .then_some(()),
        _ => None,
    });

    // A late joiner receives the edited column in full (it differs from
    // the seed), with the brick in it.
    let mut c = Client::connect(&addr, "Carla", 4, [0; 5], T).expect("Carla connects");
    let (cx, cz) = (target[0].div_euclid(16), target[2].div_euclid(16));
    let col = wait(&mut c, "custom column", |m| match m {
        ServerMsg::Column { cx: x, cz: z, data } if (*x, *z) == (cx, cz) => {
            decode_column(data, cx, cz)
        }
        _ => None,
    });
    let (lx, lz) = (
        target[0].rem_euclid(16) as usize,
        target[2].rem_euclid(16) as usize,
    );
    assert_eq!(col.get(lx, 120, lz), BRICK);

    // Chat: cleaned by the server and delivered to everyone, sender included.
    a.send(&ClientMsg::Chat("  ¡hola\u{7} a todos!  ".into()));
    a.flush();
    let hello = |m: &ServerMsg| {
        matches!(m, ServerMsg::Chat { from, text } if *from == aid && text == "¡hola a todos!")
            .then_some(())
    };
    wait(&mut b, "chat on B", hello);
    wait(&mut a, "chat echo on A", hello);

    // Flooding: of 12 lines sent at once only the burst allowance gets through.
    for k in 0..12 {
        a.send(&ClientMsg::Chat(format!("spam {k}")));
    }
    a.flush();
    let start = Instant::now();
    let mut spam = 0;
    while start.elapsed() < Duration::from_millis(400) {
        spam += b
            .poll()
            .iter()
            .filter(|m| matches!(m, ServerMsg::Chat { text, .. } if text.starts_with("spam")))
            .count();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!((1..=5).contains(&spam), "{spam} spam lines got through");

    // A leaves: the others are told.
    a.disconnect();
    wait(&mut b, "Leave(Ana)", |m| {
        matches!(m, ServerMsg::Leave { id } if *id == aid).then_some(())
    });

    stop.store(true, Ordering::Relaxed);
    let server = handle.join().unwrap();
    assert_eq!(
        server.world.get_block(target[0], target[1], target[2]),
        BRICK
    );
    assert_eq!(server.players().len(), 2); // Beto and Carla
}
