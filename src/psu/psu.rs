use crate::psu::device::ClaimedDevice;
use crate::psu::encode::{decode, encode};
use log::{debug, warn};
use rusb::{Context, UsbContext};
use std::sync::Arc;
use std::thread::sleep;
use std::time::Duration;

const VENDOR_ID: u16 = 0x1b1c;
const PRODUCT_ID: u16 = 0x1c11;

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct PsuReadings {
    pub name: String,
    pub input_voltage: f64,
    pub input_current: f64,
    pub input_power: f64,
    pub rail_12v_voltage: f64,
    pub rail_12v_current: f64,
    pub rail_12v_power: f64,
    pub rail_5v_voltage: f64,
    pub rail_5v_current: f64,
    pub rail_5v_power: f64,
    pub rail_3_3v_voltage: f64,
    pub rail_3_3v_current: f64,
    pub rail_3_3v_power: f64,
    pub temp1: f64,
    pub temp2: f64,
    pub fan_speed: f64,
    pub uptime_hours: f64,
}

#[derive(Clone)]
pub struct Psu {
    claimed_device: Arc<ClaimedDevice>,
    bus: u8,
    address: u8,
}

impl Psu {
    pub fn bus_address(&self) -> String {
        format!("{}-{}", self.bus, self.address)
    }

    pub fn discover_all(context: &Context) -> Vec<Psu> {
        let mut psus = Vec::new();
        for device in context.devices().unwrap().iter() {
            let device_desc = match device.device_descriptor() {
                Ok(desc) => desc,
                Err(_) => continue,
            };
            if device_desc.vendor_id() == VENDOR_ID && device_desc.product_id() == PRODUCT_ID {
                let bus = device.bus_number();
                let address = device.address();
                match ClaimedDevice::claim(device, 0x00) {
                    Ok(claimed) => {
                        claimed.write_control();
                        psus.push(Psu {
                            claimed_device: Arc::new(claimed),
                            bus,
                            address,
                        });
                    }
                    Err(e) => {
                        warn!("Failed to claim PSU device {}: {} - {}", bus, address, e);
                    }
                }
            }
        }
        psus
    }

    pub fn setup_dongle(&self) {
        Self::expect_zero(self.write_encoded(0, &[
            0x11, 0x02, 0x64, 0x00, 0x00, 0x00, 0x00,
        ]));
    }

    pub fn get_device_id(&self) -> String {
        format!("corsair-psu-{}-{}", self.bus, self.address)
    }

    pub fn get_device_name(&self) -> String {
        let out = self.read_data_psu(0x07, 0x9a);
        String::from_utf8_lossy(&out).to_string()
    }

    pub fn read_all(&self) -> PsuReadings {
        let name = self.get_device_name();

        let input_voltage = self.get_f64_register(0x88);
        let input_current = self.get_f64_register(0x89);
        let input_power = self.get_f64_register(0xee);

        let mut rail_12v_voltage = 0.0;
        let mut rail_12v_current = 0.0;
        let mut rail_12v_power = 0.0;
        let mut rail_5v_voltage = 0.0;
        let mut rail_5v_current = 0.0;
        let mut rail_5v_power = 0.0;
        let mut rail_3_3v_voltage = 0.0;
        let mut rail_3_3v_current = 0.0;
        let mut rail_3_3v_power = 0.0;

        for rail_idx in 0..3 {
            self.set_rail(rail_idx);
            self.set_12v_page(0);
            let v = self.get_rail_voltage();
            let c = self.get_rail_current();
            let p = self.get_rail_watts();
            match rail_idx {
                0 => { rail_12v_voltage = v; rail_12v_current = c; rail_12v_power = p; }
                1 => { rail_5v_voltage = v; rail_5v_current = c; rail_5v_power = p; }
                _ => { rail_3_3v_voltage = v; rail_3_3v_current = c; rail_3_3v_power = p; }
            }
        }

        self.set_rail(0);

        let uptime_hours = self.get_uptime_hours();
        let temp1 = self.get_temp1();
        let temp2 = self.get_temp2();
        let fan_speed = self.get_fan_speed();

        debug!(
            "PSU {} readings: name={}, input_power={:.1}W, temp1={:.1}C, fan={:.0}rpm",
            self.get_device_id(),
            name,
            input_power,
            temp1,
            fan_speed
        );

        PsuReadings {
            name,
            input_voltage,
            input_current,
            input_power,
            rail_12v_voltage,
            rail_12v_current,
            rail_12v_power,
            rail_5v_voltage,
            rail_5v_current,
            rail_5v_power,
            rail_3_3v_voltage,
            rail_3_3v_current,
            rail_3_3v_power,
            temp1,
            temp2,
            fan_speed,
            uptime_hours,
        }
    }

    pub fn set_fan_mode(&self, mode: u8) {
        let mode: [u8; 1] = [mode];
        self.write_data_psu(0xf0, &mode);
    }

    pub fn set_fan_speed_percent(&self, speed: u8) {
        let percent: [u8; 1] = [speed];
        self.write_data_psu(0x3b, &percent);
    }

    pub fn release(&self) {
        self.claimed_device.release();
    }

    fn write_encoded(&self, command: usize, msg: &[u8]) -> Vec<u8> {
        let encoded = encode(command, msg);
        let written = self.claimed_device.write_bulk(&encoded);
        if written != encoded.len() {
            warn!("PSU write_bulk: expected {} bytes, wrote {}", encoded.len(), written);
        }
        self.read_and_decode()
    }

    fn read_and_decode(&self) -> Vec<u8> {
        let mut result = self.claimed_device.read_bulk();
        while result.last().copied() != Some(0) {
            result.append(&mut self.claimed_device.read_bulk());
        }
        decode(&result)
    }

    fn read_data_psu(&self, len: u8, reg: u8) -> Vec<u8> {
        let header: [u8; 7] = [0x13, 0x03, 0x06, 0x01, 0x07, len, reg];
        Self::expect_zero(self.write_encoded(0, &header));
        Self::expect_ok(self.write_encoded(0, &[0x12]));
        self.write_encoded(0, &[0x08, 0x07, len])
    }

    fn write_data_psu(&self, reg: u8, data: &[u8]) -> Vec<u8> {
        let header: [u8; 5] = [0x13, 0x01, 0x04, data.len() as u8, reg];
        let join: Vec<u8> = header.iter().chain(data.iter()).cloned().collect();
        Self::expect_zero(self.write_encoded(0, &join));
        self.write_encoded(0, &[0x12])
    }

    fn get_f64_register(&self, register: u8) -> f64 {
        let out = self.read_data_psu(0x02, register);
        convert_byte_float(&out)
    }

    fn get_uptime_hours(&self) -> f64 {
        let out = self.read_data_psu(0x02, 0xd2);
        if out.len() >= 2 {
            let seconds = (out[0] as i64) + ((out[1] as i64) << 8);
            seconds as f64 / (60.0 * 60.0)
        } else {
            0.0
        }
    }

    fn get_rail_voltage(&self) -> f64 {
        let out = self.read_data_psu(0x02, 0x8b);
        convert_byte_float(&out)
    }

    fn get_rail_current(&self) -> f64 {
        let out = self.read_data_psu(0x02, 0x8c);
        convert_byte_float(&out)
    }

    fn get_rail_watts(&self) -> f64 {
        let out = self.read_data_psu(0x02, 0x96);
        convert_byte_float(&out)
    }

    fn get_fan_speed(&self) -> f64 {
        self.get_f64_register(0x90)
    }

    fn get_temp1(&self) -> f64 {
        self.get_f64_register(0x8e)
    }

    fn get_temp2(&self) -> f64 {
        self.get_f64_register(0x8d)
    }

    fn set_12v_page(&self, page_number: u8) -> u8 {
        let page: [u8; 1] = [page_number];
        self.write_data_psu(0xe7, &page);
        sleep(Duration::from_millis(2));
        let r = self.read_data_psu(0x01, 0xe7);
        if r.len() >= 1 { r[0] } else { 0 }
    }

    fn set_rail(&self, page_number: u8) -> u8 {
        let page: [u8; 1] = [page_number];
        self.write_data_psu(0x00, &page);
        sleep(Duration::from_millis(2));
        let r = self.read_data_psu(0x01, 0x00);
        if r.len() >= 1 { r[0] } else { 0 }
    }

    fn expect_zero(response: Vec<u8>) {
        if response.len() != 1 {
            debug!("PSU expect_zero: unexpected length {}", response.len());
        } else if response[0] != 0 {
            debug!("PSU expect_zero: error 0x{:02x}", response[0]);
        }
    }

    fn expect_ok(response: Vec<u8>) {
        if response.len() != 2 {
            debug!("PSU expect_ok: unexpected length {}", response.len());
        } else if response[0] != 0 {
            debug!("PSU expect_ok: error 0x{:02x}", response[0]);
        }
    }
}

fn convert_byte_float(data: &[u8]) -> f64 {
    if data.len() < 2 {
        return 0.0;
    }
    let mut p1 = ((data[1] as i32) >> 3) & 31;
    if p1 > 15 {
        p1 -= 32;
    }
    let mut p2 = ((data[1] as i32) & 7) * 256 + (data[0] as i32);
    if p2 > 1024 {
        p2 = -(65536 - (p2 | 63488));
    }
    (p2 as f64) * 2.0_f64.powf(p1 as f64)
}