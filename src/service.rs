use crate::device_service::v1::device_service_server::DeviceService;
use crate::device_service::v1::{
    CustomFunctionOneRequest, CustomFunctionOneResponse, EnableManualFanControlRequest,
    EnableManualFanControlResponse, FixedDutyRequest, FixedDutyResponse, HealthRequest,
    HealthResponse, InitializeDeviceRequest, InitializeDeviceResponse, LcdRequest, LcdResponse,
    LightingRequest, LightingResponse, ListDevicesRequest, ListDevicesResponse,
    ResetChannelRequest, ResetChannelResponse, ShutdownRequest, ShutdownResponse,
    SpeedProfileRequest, SpeedProfileResponse, StatusRequest, StatusResponse, health_response,
};
use crate::models::v1::{self, Device};
use crate::psu::Psu;
use crate::{SERVICE_ID, VERSION};
use log::{debug, info};
use parking_lot::Mutex;
use std::collections::HashMap;
use tonic::{Request, Response, Status};

pub struct PsuService {
    psus: Mutex<Vec<Psu>>,
    devices: Vec<Device>,
}

impl PsuService {
    pub fn new(psus: Vec<Psu>) -> Self {
        let devices = Self::build_devices(&psus);
        info!("Registered {} device(s) with CoolerControl", devices.len());
        PsuService {
            psus: Mutex::new(psus),
            devices,
        }
    }

    fn build_devices(psus: &[Psu]) -> Vec<Device> {
        let mut devices = Vec::new();

        for psu in psus {
            let device_id = psu.get_device_id();
            let device_name = psu.get_device_name();

            // Only the fan channel - power/voltage/current are temp entries reported as Watts
            let mut channels = HashMap::new();
            channels.insert(
                "fan".to_string(),
                v1::ChannelInfo {
                    label: Some("PSU Fan".to_string()),
                    options: Some(v1::channel_info::Options::SpeedOptions(
                        v1::SpeedOptions {
                            min_duty: 0,
                            max_duty: 100,
                            fixed_enabled: true,
                            extension: None,
                        },
                    )),
                },
            );

            let mut temps = HashMap::new();
            let temp_labels: [(&str, &str, u32); 14] = [
                ("temp1", "Internal Temp 1", 1),
                ("temp2", "Internal Temp 2", 2),
                ("input_power", "Input Power", 3),
                ("rail_12v_power", "12V Rail Power", 4),
                ("rail_5v_power", "5V Rail Power", 5),
                ("rail_3_3v_power", "3.3V Rail Power", 6),
                ("input_voltage", "Input Voltage (V)", 7),
                ("input_current", "Input Current (A)", 8),
                ("rail_12v_voltage", "12V Rail Voltage (V)", 9),
                ("rail_12v_current", "12V Rail Current (A)", 10),
                ("rail_5v_voltage", "5V Rail Voltage (V)", 11),
                ("rail_5v_current", "5V Rail Current (A)", 12),
                ("rail_3_3v_voltage", "3.3V Rail Voltage (V)", 13),
                ("rail_3_3v_current", "3.3V Rail Current (A)", 14),
            ];
            for (id, label, number) in temp_labels {
                temps.insert(
                    id.to_string(),
                    v1::TempInfo {
                        label: label.to_string(),
                        number,
                    },
                );
            }

            let driver_info = v1::DriverInfo {
                name: Some("Corsair iSeries PSU".to_string()),
                version: Some(VERSION.to_string()),
                locations: vec![],
            };

            devices.push(Device {
                id: device_id,
                name: device_name.clone(),
                uid_info: Some(format!("usb-{}-{}", psu.bus_address(), device_name)),
                info: Some(v1::DeviceInfo {
                    channels,
                    temps,
                    lighting_speeds: vec![],
                    temp_min: Some(0.0),
                    temp_max: Some(100.0),
                    profile_min_length: None,
                    profile_max_length: None,
                    model: Some(device_name),
                    driver_info: Some(driver_info),
                }),
            });
        }

        devices
    }

    fn get_psu(&self, device_id: &str) -> Result<Psu, Status> {
        let psus = self.psus.lock();
        for psu in psus.iter() {
            if psu.get_device_id() == device_id {
                return Ok(psu.clone());
            }
        }
        Err(Status::not_found(format!("Device '{}' not found", device_id)))
    }
}

#[tonic::async_trait]
impl DeviceService for PsuService {
    async fn health(
        &self,
        _request: Request<HealthRequest>,
    ) -> Result<Response<HealthResponse>, Status> {
        let reply = HealthResponse {
            name: SERVICE_ID.to_string(),
            version: VERSION.to_string(),
            status: health_response::Status::Ok.into(),
            uptime_seconds: 1,
        };
        Ok(Response::new(reply))
    }

    async fn list_devices(
        &self,
        _request: Request<ListDevicesRequest>,
    ) -> Result<Response<ListDevicesResponse>, Status> {
        Ok(Response::new(ListDevicesResponse {
            devices: self.devices.clone(),
        }))
    }

    async fn initialize_device(
        &self,
        request: Request<InitializeDeviceRequest>,
    ) -> Result<Response<InitializeDeviceResponse>, Status> {
        let device_id = &request.get_ref().device_id;
        if let Ok(psu) = self.get_psu(device_id) {
            psu.setup_dongle();
            info!("Initialized PSU device: {}", device_id);
        }
        Ok(Response::new(InitializeDeviceResponse {}))
    }

    async fn shutdown(
        &self,
        _request: Request<ShutdownRequest>,
    ) -> Result<Response<ShutdownResponse>, Status> {
        for psu in self.psus.lock().iter() {
            psu.release();
        }
        Ok(Response::new(ShutdownResponse {}))
    }

    async fn status(
        &self,
        request: Request<StatusRequest>,
    ) -> Result<Response<StatusResponse>, Status> {
        let device_id = &request.get_ref().device_id;
        let psu = self.get_psu(device_id)?;

        let readings = psu.read_all();
        let mut status = Vec::new();

        // Fan status
        let fan_duty = if readings.fan_speed > 0.0 {
            (readings.fan_speed / 3000.0 * 100.0).min(100.0)
        } else {
            0.0
        };
        status.push(v1::Status {
            id: "fan".to_string(),
            metric: Some(v1::status::Metric::Speed(v1::status::FanSpeed {
                duty: Some(fan_duty),
                rpm: Some(readings.fan_speed as u32),
            })),
        });

        // Temperature readings (actual temps)
        status.push(v1::Status {
            id: "temp1".to_string(),
            metric: Some(v1::status::Metric::Temp(readings.temp1)),
        });
        status.push(v1::Status {
            id: "temp2".to_string(),
            metric: Some(v1::status::Metric::Temp(readings.temp2)),
        });

        // Power readings as watts (displays with energy icon)
        status.push(v1::Status {
            id: "input_power".to_string(),
            metric: Some(v1::status::Metric::Watts(readings.input_power)),
        });
        status.push(v1::Status {
            id: "rail_12v_power".to_string(),
            metric: Some(v1::status::Metric::Watts(readings.rail_12v_power)),
        });
        status.push(v1::Status {
            id: "rail_5v_power".to_string(),
            metric: Some(v1::status::Metric::Watts(readings.rail_5v_power)),
        });
        status.push(v1::Status {
            id: "rail_3_3v_power".to_string(),
            metric: Some(v1::status::Metric::Watts(readings.rail_3_3v_power)),
        });

        // Voltage/current readings as watts (displays with energy icon instead of temperature)
        let sensor_readings: [(&str, f64); 8] = [
            ("input_voltage", readings.input_voltage),
            ("input_current", readings.input_current),
            ("rail_12v_voltage", readings.rail_12v_voltage),
            ("rail_12v_current", readings.rail_12v_current),
            ("rail_5v_voltage", readings.rail_5v_voltage),
            ("rail_5v_current", readings.rail_5v_current),
            ("rail_3_3v_voltage", readings.rail_3_3v_voltage),
            ("rail_3_3v_current", readings.rail_3_3v_current),
        ];
        for (id, value) in &sensor_readings {
            status.push(v1::Status {
                id: id.to_string(),
                metric: Some(v1::status::Metric::Watts(*value)),
            });
        }

        debug!("PSU {} status: {} readings", device_id, status.len());

        Ok(Response::new(StatusResponse { status }))
    }

    async fn reset_channel(
        &self,
        request: Request<ResetChannelRequest>,
    ) -> Result<Response<ResetChannelResponse>, Status> {
        let req = request.get_ref();
        let psu = self.get_psu(&req.device_id)?;
        if req.channel_id == "fan" {
            psu.set_fan_mode(0);
        }
        Ok(Response::new(ResetChannelResponse {}))
    }

    async fn enable_manual_fan_control(
        &self,
        request: Request<EnableManualFanControlRequest>,
    ) -> Result<Response<EnableManualFanControlResponse>, Status> {
        let req = request.get_ref();
        let psu = self.get_psu(&req.device_id)?;
        if req.channel_id == "fan" {
            psu.set_fan_mode(1);
        }
        Ok(Response::new(EnableManualFanControlResponse {}))
    }

    async fn fixed_duty(
        &self,
        request: Request<FixedDutyRequest>,
    ) -> Result<Response<FixedDutyResponse>, Status> {
        let req = request.get_ref();
        let psu = self.get_psu(&req.device_id)?;
        if req.channel_id == "fan" {
            let speed = (req.duty as u16).min(100) as u8;
            psu.set_fan_speed_percent(speed);
            debug!("Set PSU fan speed to {}%", speed);
        }
        Ok(Response::new(FixedDutyResponse {}))
    }

    async fn speed_profile(
        &self,
        _request: Request<SpeedProfileRequest>,
    ) -> Result<Response<SpeedProfileResponse>, Status> {
        Err(Status::unimplemented("Speed profiles not supported on this device"))
    }

    async fn lighting(
        &self,
        _request: Request<LightingRequest>,
    ) -> Result<Response<LightingResponse>, Status> {
        Err(Status::unimplemented("No lighting channels"))
    }

    async fn lcd(&self, _request: Request<LcdRequest>) -> Result<Response<LcdResponse>, Status> {
        Err(Status::unimplemented("No LCD channels"))
    }

    async fn custom_function_one(
        &self,
        _request: Request<CustomFunctionOneRequest>,
    ) -> Result<Response<CustomFunctionOneResponse>, Status> {
        Err(Status::unimplemented("No custom functions"))
    }
}