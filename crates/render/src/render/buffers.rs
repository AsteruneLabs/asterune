use wgpu::{Buffer, BufferDescriptor, BufferUsages, Device};

fn create(device: &Device, label: &str, size: u64, usage: BufferUsages) -> Buffer {
    device.create_buffer(&BufferDescriptor {
        label: Some(label),
        size,
        usage,
        mapped_at_creation: false,
    })
}

pub fn uniform(device: &Device, label: &str, size: u64) -> Buffer {
    create(
        device,
        label,
        size,
        BufferUsages::UNIFORM | BufferUsages::COPY_DST,
    )
}

pub fn storage(device: &Device, label: &str, size: u64) -> Buffer {
    create(
        device,
        label,
        size,
        BufferUsages::STORAGE | BufferUsages::COPY_DST,
    )
}

pub fn readback(device: &Device, label: &str, size: u64) -> Buffer {
    create(
        device,
        label,
        size,
        BufferUsages::MAP_READ | BufferUsages::COPY_DST,
    )
}

pub(crate) fn with_room(wanted: u64) -> u64 {
    wanted.next_multiple_of((wanted.next_power_of_two() / 16).max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffer_slack_never_exceeds_one_eighth() {
        for wanted in [1, 7, 64, 65, 1_000, 4_097, 131_073, 1 << 20] {
            let room = with_room(wanted);
            assert!(room >= wanted, "{room} does not hold {wanted}");
            assert!(room - wanted <= wanted / 8, "{room} for {wanted}");
        }
    }
}
