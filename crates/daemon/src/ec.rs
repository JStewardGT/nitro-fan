use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::FileExt;
use std::thread;
use std::time::Duration;

// Standard ACPI EC I/O ports
const EC_DATA_PORT: u64 = 0x62;
const EC_CMD_PORT: u64 = 0x66;
const EC_STAT_OBF: u8 = 0x01; // Output Buffer Full
const EC_STAT_IBF: u8 = 0x02; // Input Buffer Full
const EC_CMD_READ: u8 = 0x80;
const EC_CMD_WRITE: u8 = 0x81;

// Acer Nitro AN515-52 / AN515-51 EC registers (verified against active nbfc config)
pub const REG_COOLBOOST: u8 = 0x10; // 16: 0x00 off, 0x01 on
pub const REG_CPU_RPM_LO: u8 = 0x13; // 19..=20: 16-bit LE RPM
pub const REG_GPU_RPM_LO: u8 = 0x15; // 21..=22: 16-bit LE RPM
pub const REG_GPU_MODE: u8 = 0x21; // 33: 0x10 auto BIOS, 0x30 manual
pub const REG_CPU_MODE: u8 = 0x22; // 34: 0x04 auto BIOS, 0x0C manual
pub const REG_CPU_DUTY: u8 = 0x37; // 55: 0..=100%
pub const REG_GPU_DUTY: u8 = 0x3A; // 58: 0..=100%

const COOLBOOST_OFF: u8 = 0x00;
const COOLBOOST_ON: u8 = 0x01;
const GPU_MODE_AUTO: u8 = 0x10;
const GPU_MODE_MANUAL: u8 = 0x30;
const CPU_MODE_AUTO: u8 = 0x04;
const CPU_MODE_MANUAL: u8 = 0x0C;

const EC_POLL_MAX_ITERS: usize = 1000;
const EC_POLL_SLEEP: Duration = Duration::from_micros(100);

pub trait EmbeddedController {
    fn init_manual_mode(&mut self) -> io::Result<()>;
    fn apply_fans(&mut self, cpu_pct: u8, gpu_pct: u8, coolboost: bool) -> io::Result<()>;
    fn read_cpu_rpm(&mut self) -> io::Result<u16>;
    fn read_gpu_rpm(&mut self) -> io::Result<u16>;
    fn reset_to_bios_auto(&mut self) -> io::Result<()>;
}

pub struct DevPortEc {
    port: File,
    manual_active: bool,
}

impl DevPortEc {
    pub fn open() -> io::Result<Self> {
        let port = OpenOptions::new().read(true).write(true).open("/dev/port")?;
        Ok(Self {
            port,
            manual_active: false,
        })
    }

    fn read_port(&self, addr: u64) -> io::Result<u8> {
        let mut buf = [0u8; 1];
        self.port.read_exact_at(&mut buf, addr)?;
        Ok(buf[0])
    }

    fn write_port(&self, addr: u64, value: u8) -> io::Result<()> {
        self.port.write_all_at(&[value], addr)
    }

    fn wait_status(&self, mask: u8, expected: u8) -> io::Result<()> {
        for _ in 0..EC_POLL_MAX_ITERS {
            let status = self.read_port(EC_CMD_PORT)?;
            if (status & mask) == expected {
                return Ok(());
            }
            thread::sleep(EC_POLL_SLEEP);
        }
        Err(io::Error::new(
            io::ErrorKind::TimedOut,
            format!("EC status timeout (mask=0x{mask:02X}, expected=0x{expected:02X})"),
        ))
    }

    fn drain_obf(&self) -> io::Result<()> {
        for _ in 0..16 {
            let status = self.read_port(EC_CMD_PORT)?;
            if (status & EC_STAT_OBF) == 0 {
                break;
            }
            let _ = self.read_port(EC_DATA_PORT)?;
        }
        Ok(())
    }

    fn read_byte(&mut self, reg: u8) -> io::Result<u8> {
        self.wait_status(EC_STAT_IBF, 0)?;
        self.drain_obf()?;
        self.write_port(EC_CMD_PORT, EC_CMD_READ)?;
        self.wait_status(EC_STAT_IBF, 0)?;
        self.write_port(EC_DATA_PORT, reg)?;
        self.wait_status(EC_STAT_OBF, EC_STAT_OBF)?;
        self.read_port(EC_DATA_PORT)
    }

    fn write_byte(&mut self, reg: u8, val: u8) -> io::Result<()> {
        self.wait_status(EC_STAT_IBF, 0)?;
        self.write_port(EC_CMD_PORT, EC_CMD_WRITE)?;
        self.wait_status(EC_STAT_IBF, 0)?;
        self.write_port(EC_DATA_PORT, reg)?;
        self.wait_status(EC_STAT_IBF, 0)?;
        self.write_port(EC_DATA_PORT, val)?;
        self.wait_status(EC_STAT_IBF, 0)?;
        Ok(())
    }

    fn read_word_le(&mut self, reg_lo: u8) -> io::Result<u16> {
        let lo = self.read_byte(reg_lo)?;
        let hi = self.read_byte(reg_lo.wrapping_add(1))?;
        Ok(u16::from_le_bytes([lo, hi]))
    }

    pub fn reset_once() -> io::Result<()> {
        let mut ec = Self::open()?;
        ec.reset_to_bios_auto()?;
        ec.manual_active = false;
        Ok(())
    }
}

impl EmbeddedController for DevPortEc {
    fn init_manual_mode(&mut self) -> io::Result<()> {
        self.write_byte(REG_CPU_MODE, CPU_MODE_MANUAL)?;
        self.write_byte(REG_GPU_MODE, GPU_MODE_MANUAL)?;
        self.write_byte(REG_COOLBOOST, COOLBOOST_OFF)?;
        self.manual_active = true;
        Ok(())
    }

    fn apply_fans(&mut self, cpu_pct: u8, gpu_pct: u8, coolboost: bool) -> io::Result<()> {
        // Re-assert manual mode bytes so control survives BIOS resets / suspend
        self.write_byte(REG_CPU_MODE, CPU_MODE_MANUAL)?;
        self.write_byte(REG_GPU_MODE, GPU_MODE_MANUAL)?;
        self.write_byte(REG_CPU_DUTY, cpu_pct.min(100))?;
        self.write_byte(REG_GPU_DUTY, gpu_pct.min(100))?;
        self.write_byte(
            REG_COOLBOOST,
            if coolboost { COOLBOOST_ON } else { COOLBOOST_OFF },
        )?;
        self.manual_active = true;
        Ok(())
    }

    fn read_cpu_rpm(&mut self) -> io::Result<u16> {
        self.read_word_le(REG_CPU_RPM_LO)
    }

    fn read_gpu_rpm(&mut self) -> io::Result<u16> {
        self.read_word_le(REG_GPU_RPM_LO)
    }

    fn reset_to_bios_auto(&mut self) -> io::Result<()> {
        // Give BIOS a safe starting point before returning control
        let _ = self.write_byte(REG_CPU_DUTY, 50);
        let _ = self.write_byte(REG_GPU_DUTY, 50);
        let r1 = self.write_byte(REG_CPU_MODE, CPU_MODE_AUTO);
        let r2 = self.write_byte(REG_GPU_MODE, GPU_MODE_AUTO);
        let r3 = self.write_byte(REG_COOLBOOST, COOLBOOST_ON);
        self.manual_active = false;
        r1.and(r2).and(r3)
    }
}

impl Drop for DevPortEc {
    fn drop(&mut self) {
        if self.manual_active {
            if let Err(e) = self.reset_to_bios_auto() {
                eprintln!("nitro-fan-daemon: ERROR resetting EC to BIOS Auto on drop: {e}");
            } else {
                eprintln!("nitro-fan-daemon: EC reset to BIOS Auto");
            }
        }
    }
}

#[derive(Default)]
pub struct MockEc {
    pub cpu_pct: u8,
    pub gpu_pct: u8,
    pub coolboost: bool,
    pub manual_active: bool,
    pub reset_called: bool,
}

impl MockEc {
    pub fn new() -> Self {
        Self::default()
    }
}

impl EmbeddedController for MockEc {
    fn init_manual_mode(&mut self) -> io::Result<()> {
        self.manual_active = true;
        Ok(())
    }

    fn apply_fans(&mut self, cpu_pct: u8, gpu_pct: u8, coolboost: bool) -> io::Result<()> {
        self.cpu_pct = cpu_pct.min(100);
        self.gpu_pct = gpu_pct.min(100);
        self.coolboost = coolboost;
        self.manual_active = true;
        Ok(())
    }

    fn read_cpu_rpm(&mut self) -> io::Result<u16> {
        Ok(u16::from(self.cpu_pct) * 61)
    }

    fn read_gpu_rpm(&mut self) -> io::Result<u16> {
        Ok(u16::from(self.gpu_pct) * 61)
    }

    fn reset_to_bios_auto(&mut self) -> io::Result<()> {
        self.manual_active = false;
        self.reset_called = true;
        Ok(())
    }
}

impl Drop for MockEc {
    fn drop(&mut self) {
        if self.manual_active {
            let _ = self.reset_to_bios_auto();
            eprintln!("nitro-fan-daemon: [dry-run] MockEC reset to BIOS Auto");
        }
    }
}
