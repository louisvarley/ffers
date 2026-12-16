//! Temporary probe; delete after the investigation. Writes one line a system
//! to `FFE_OUT`: a hash of everything generated, or PANIC or HANG.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::Write;
use std::sync::{mpsc, Arc};
use std::time::Duration;

#[test]
#[ignore]
fn probe() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let content = Arc::new(
        ffe_content::read(&std::fs::read(root.join(".cache/ui11/data.bin")).unwrap()).unwrap(),
    );
    let sector =
        ffe_core::sector::Tables::new(content.asset("base:world/galaxy-tables").unwrap()).unwrap();
    let systems =
        ffe_core::galaxy::Tables::new(content.asset("base:world/system-tables").unwrap()).unwrap();
    let strings =
        ffe_core::sector::Strings::new(content.asset("base:text/system-strings").unwrap()).unwrap();
    let nav = ffe_rs::navigation::Navigator::new_game(&content, 0).unwrap();
    let home = nav.current_system_code();
    let (hx, hy) = ((home & 0x1fff) as i32, ((home >> 13) & 0x1fff) as i32);
    let mut sectors = Vec::new();
    for dy in -40..=40 {
        for dx in -40..=40 {
            sectors.push(((hx + dx) as u16 & 0x1fff, (hy + dy) as u16 & 0x1fff));
        }
    }
    let mut roll = 0x9e37_79b9_7f4a_7c15_u64;
    for _ in 0..30_000 {
        roll = roll.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(1);
        sectors.push(((roll >> 20) as u16 & 0x1fff, (roll >> 40) as u16 & 0x1fff));
    }
    let mut all = Vec::new();
    for (x, y) in sectors {
        for n in 0..sector.stars(x, y).len().min(64) {
            let code = u32::from(x) | u32::from(y) << 13 | (n as u32) << 26;
            if let Some(params) = ffe_core::sysgen::params_for(code, &sector, &systems, &strings) {
                all.push(params);
            }
        }
    }
    println!("{} systems", all.len());
    std::panic::set_hook(Box::new(|_| {}));
    let all = Arc::new(all);
    let spawn = |from: usize| {
        let (send, receive) = mpsc::channel();
        let all = all.clone();
        let content = content.clone();
        std::thread::spawn(move || {
            let blob = content.asset("base:world/system-tables").unwrap();
            let names =
                ffe_core::names::Names::new(content.asset("base:text/names").unwrap()).unwrap();
            let mut generator =
                ffe_core::sysgen::Generator::new(ffe_core::galaxy::Tables::new(blob).unwrap());
            generator.set_names(&names);
            for params in &all[from..] {
                generator.list.fill(0);
                generator.state = [0; 2];
                let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    generator.generate(params)
                }));
                let line = match made {
                    Ok(Ok(count)) => {
                        let mut hash = DefaultHasher::new();
                        (
                            count,
                            &generator.list,
                            generator.state,
                            generator.starports,
                            generator.stations,
                            generator.allegiance,
                            generator.major_bodies(),
                            &generator.uncertain,
                        )
                            .hash(&mut hash);
                        format!("{:016x}", hash.finish())
                    }
                    Ok(Err(error)) => format!("ERROR {error}"),
                    Err(_) => "PANIC".into(),
                };
                if send.send(line).is_err() {
                    return;
                }
            }
        });
        receive
    };
    let mut out = std::io::BufWriter::new(
        std::fs::File::create(std::env::var_os("FFE_OUT").unwrap()).unwrap(),
    );
    let mut worker = spawn(0);
    for index in 0..all.len() {
        let line = match worker.recv_timeout(Duration::from_secs(2)) {
            Ok(line) => line,
            Err(_) => {
                worker = spawn(index + 1);
                "HANG".into()
            }
        };
        let p = &all[index];
        writeln!(
            out,
            "{} {line} stars {} mass {:#x} population {}",
            p.code, p.stars, p.mass, p.population
        )
        .unwrap();
    }
}
