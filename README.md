# WaterRower USB to FTMS

This is a standalone Rust program for a WaterRower S4 USB monitor. It sends FTMS
rower data over Bluetooth LE via Linux BlueZ; started out based on the rowbridge.py
from here: https://github.com/intecsys/rowbox

I didn't want all the bells and whistles, just a reliable replacement for the terrible
S4 CommModule which WaterRower sell for £100. This costs about £10.

App | Description
-- | --
Water Rower | Seen working on Adnroid
KinoMap | Seen working on Android

The program discovers the S4 by USB ID `04d8:000a`, checks the S4 handshake,
and retries after disconnects. That USB ID is not unique to WaterRower, so
unplug other devices with the same ID or explicitly choose a port. A connected
client receives stroke rate and count, distance, pace, power, calories,
elapsed time and (when available) heart rate. Notifications stop while the S4
is disconnected. The first stroke count after reconnect establishes a baseline.

## Requirements

- Raspberry Pi OS or another Linux distribution, USB host/OTG and an S4 with
  the USB interface. Older RS-232 S4 monitors are not supported.
- A Bluetooth adapter (or built in bluetooth) supported by BlueZ that 
  supports BLE peripheral advertising and GATT. 
  Pi models without onboard Bluetooth need a suitable USB adapter.#
- No particular Pi model or architecture is hard-coded; actual
  support depends on the OS, Rust toolchain, adapter and available memory.
- A recent stable Rust toolchain, BlueZ, D-Bus development headers and libudev
  development headers. On Debian-based systems:

```sh
sudo apt install bluez libdbus-1-dev libudev-dev pkg-config build-essential
```

  Install Rust using your distribution or the official Rust installation
  instructions, ensuring the compiler is recent enough for the locked
  dependencies. Build on the Pi or use an appropriate Linux cross toolchain.
  
  If you are using a small device, sucha Rpi Zero 2 W, install Rust with **--profile minimal**

## Build and run

*** BUILD AND RUN ON THE TARGET DEVICE ***

```sh
cargo build --release --locked
sudo systemctl enable --now bluetooth
sudo ./target/release/rower-ftms
```

The device advertises as **WaterRower S4**. Running as root is the simplest
way to access the serial device and register a BlueZ GATT application; a
non-root installation needs appropriate serial-device and D-Bus permissions.
Stop any existing Rowbox bridge first: two programs cannot share the same S4
serial port or necessarily advertise simultaneously.

- Use `--port /dev/ttyACM0` to override USB detection
- Use `--adapter hci0` to choose a BlueZ adapter explicitly. Without
an override BlueZ's default adapter is used. 

If multiple USB devices match, the program waits for an explicit port rather 
than picking one arbitrarily. If the Bluetooth daemon or adapter is unavailable 
at startup the program exits with an error; a service manager can restart it.

## Auto start

### /etc/rc.local

```sh
/home/<YOUR USER>/rower-ftms/target/release/rower-ftms >> /var/log/rower-ftms.log 2>&1 &
exit 0
```

Make executable:

```sh
sudo chmod +x /etc/rc.local
```

## Rotate logs

### /etc/logrotate.d/rower-ftms

```sh
/var/log/rower-ftms.log {
    daily
    rotate 7
    compress
    missingok
    notifempty
    copytruncate
}
```

## As a systemd service

```rc.local``` can be a bit flaky on rpi, so this is systemd service config

### /etc/systemd/system/rower-ftms.service

```ini
[Unit]
Description=Waterrower S4 to BT bridge
After=multi-user.target

[Service]
Type=idle
User=paul
ExecStart=/home/<YOUR USER>/rower-ftms/target/release/rower-ftms
Restart=always

[Install]
WantedBy=multi-user.target
```

```sh
> sudo systemctl daemon-reload      # reload systemd service definitions
> sudo systemctl start rower-ftms   # run the service
> sudo systemctl enable rower-ftms  # run at startup
> sudo journalctl -u rower-ftms     # see the log
```

You should see something like:

```sh
Dec 02 11:28:15 rower rower-ftms[1478]: FTMS advertising on hci0
Dec 02 11:28:15 rower rower-ftms[1478]: S4 connected: /dev/ttyACM0
```
