use parking_lot::Mutex;
use rusb::{Context, Device, DeviceHandle, Error};
use std::time::Duration;

pub struct ClaimedDevice {
    handle: Mutex<DeviceHandle<Context>>,
    interface: u8,
    read_address: u8,
    write_address: u8,
}

impl ClaimedDevice {
    pub fn claim(device: Device<Context>, interface: u8) -> Result<ClaimedDevice, Error> {
        let handle = device.open()?;
        let read_address = 0x82;
        let write_address = 0x02;
        let _ = handle.detach_kernel_driver(interface);
        handle.claim_interface(interface)?;
        handle.reset()?;
        Ok(ClaimedDevice {
            handle: Mutex::new(handle),
            interface,
            read_address,
            write_address,
        })
    }

    pub fn write_control(&self) {
        let handle = self.handle.lock();
        let _ = handle.write_control(0x40, 0x02, 0x0002, 0, &[], Self::get_timeout());
    }

    pub fn read_bulk(&self) -> Vec<u8> {
        let mut resp: [u8; 4096] = [0; 4096];
        let handle = self.handle.lock();
        let result = match handle.read_bulk(self.read_address, &mut resp, Self::get_timeout()) {
            Ok(n) => n,
            Err(_) => return Vec::new(),
        };
        Vec::from(&resp[0..result])
    }

    pub fn write_bulk(&self, data: &[u8]) -> usize {
        let handle = self.handle.lock();
        std::thread::sleep(Duration::from_millis(1));
        handle.write_bulk(self.write_address, data, Self::get_timeout()).unwrap_or(0)
    }

    fn get_timeout() -> Duration {
        Duration::from_secs(4)
    }

    pub fn release(&self) {
        let handle = self.handle.lock();
        let _ = handle.release_interface(self.interface);
    }
}