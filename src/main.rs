// SPDX-License-Identifier: GPL-3.0-or-later
mod data;
mod serial;

use bluer::{
    adv::Advertisement,
    gatt::local::{
        Application, Characteristic, CharacteristicNotify, CharacteristicNotifyMethod,
        CharacteristicRead, Service,
    },
};
use data::Rower;
use futures::FutureExt;
use std::{
    error::Error,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use uuid::Uuid;

fn uuid(short: u16) -> Uuid {
    Uuid::from_u128(((short as u128) << 96) | 0x0000_0000_0000_1000_8000_0080_5f9b_34fb)
}

fn readable(short: u16, value: Vec<u8>) -> Characteristic {
    Characteristic {
        uuid: uuid(short),
        read: Some(CharacteristicRead {
            read: true,
            fun: Box::new(move |_| {
                let value = value.clone();
                async move { Ok(value) }.boxed()
            }),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn app(state: Arc<Mutex<Rower>>) -> Application {
    let rower = Characteristic {
        uuid: uuid(0x2ad1),
        notify: Some(CharacteristicNotify {
            notify: true,
            method: CharacteristicNotifyMethod::Fun(Box::new(move |mut notifier| {
                let state = state.clone();
                async move {
                    tokio::spawn(async move {
                        let mut interval = tokio::time::interval(Duration::from_secs(1));
                        loop {
                            interval.tick().await;
                            if notifier.is_stopped() {
                                break;
                            }
                            let data = {
                                let mut rower = state.lock().expect("rower state poisoned");
                                let now = Instant::now();
                                rower.clear_stale_power(now);
                                rower.connected.then(|| rower.rower_data(now))
                            };
                            if let Some(data) = data {
                                if let Err(e) = notifier.notify(data).await {
                                    eprintln!("FTMS notification stopped: {e}");
                                    break;
                                }
                            }
                        }
                    });
                }
                .boxed()
            })),
            ..Default::default()
        }),
        ..Default::default()
    };
    Application {
        services: vec![
            Service {
                uuid: uuid(0x1826),
                primary: true,
                characteristics: vec![readable(0x2acc, vec![0x24, 0x56, 0, 0, 0, 0, 0, 0]), rower],
                ..Default::default()
            },
            Service {
                uuid: uuid(0x180a),
                primary: true,
                characteristics: vec![
                    readable(0x2a29, b"Rowbox".to_vec()),
                    readable(0x2a24, b"S4 Bridge".to_vec()),
                    readable(0x2a26, env!("CARGO_PKG_VERSION").as_bytes().to_vec()),
                    readable(0x2a28, env!("CARGO_PKG_VERSION").as_bytes().to_vec()),
                ],
                ..Default::default()
            },
        ],
        ..Default::default()
    }
}

fn args() -> Result<(Option<String>, Option<String>), String> {
    let mut port = None;
    let mut adapter = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--port" => port = Some(args.next().ok_or("--port requires a path")?),
            "--adapter" => adapter = Some(args.next().ok_or("--adapter requires a name")?),
            "--help" | "-h" => {
                println!("Usage: rower-ftms [--port /dev/ttyACM0] [--adapter hci0]");
                std::process::exit(0);
            }
            _ => return Err(format!("unknown argument: {arg}; use --help")),
        }
    }
    Ok((port, adapter))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let (port, adapter_name) = args()?;
    let session = bluer::Session::new().await?;
    let adapter = match adapter_name {
        Some(name) => session.adapter(&name)?,
        None => session.default_adapter().await?,
    };
    adapter.set_powered(true).await?;
    let state = Arc::new(Mutex::new(Rower::default()));
    let _application = adapter.serve_gatt_application(app(state.clone())).await?;

    adapter.set_alias("WaterRower S4".into()).await?;

    let advertisement = Advertisement {
        advertisement_type: bluer::adv::Type::Peripheral,
        service_uuids: [uuid(0x1826)].into_iter().collect(),
        service_data: [(uuid(0x1826), vec![0x01, 0x10, 0x00])]
            .into_iter()
            .collect(),
        local_name: Some("WaterRower".into()),
        ..Default::default()
    };
    let _advertisement = adapter.advertise(advertisement).await?;
    eprintln!("FTMS advertising on {}", adapter.name());
    std::thread::spawn(move || serial::run(port, state));
    tokio::signal::ctrl_c().await?;
    Ok(())
}
