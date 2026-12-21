//! Blocks of graphics memory holding vertices, indices or shader values.

use std::sync::Arc;

use ash::vk;
use gpu_allocator::MemoryLocation;
use gpu_allocator::vulkan::{Allocation, AllocationCreateDesc, AllocationScheme};

use crate::error::RenderError;
use crate::gpu::Gpu;

/// A Vulkan buffer and the memory behind it.
pub(crate) struct Buffer {
    gpu: Arc<Gpu>,
    handle: vk::Buffer,
    allocation: Allocation,
}

impl Buffer {
    /// Creates an uninitialised buffer of `size` bytes.
    pub(crate) fn new(
        gpu: &Arc<Gpu>,
        name: &str,
        size: usize,
        usage: vk::BufferUsageFlags,
        location: MemoryLocation,
    ) -> Result<Self, RenderError> {
        if size == 0 {
            return Err(RenderError::EmptyResource);
        }
        let create_info = vk::BufferCreateInfo::default()
            .size(vk::DeviceSize::try_from(size).map_err(|_| RenderError::ResourceTooLarge)?)
            .usage(usage)
            .sharing_mode(vk::SharingMode::EXCLUSIVE);
        // SAFETY: the device is alive and `create_info` is fully initialised.
        let handle = unsafe { gpu.device.create_buffer(&create_info, None)? };
        let mut buffer = Self {
            gpu: Arc::clone(gpu),
            handle,
            allocation: Allocation::default(),
        };

        // SAFETY: `handle` was just created from this device.
        let requirements = unsafe { gpu.device.get_buffer_memory_requirements(handle) };
        buffer.allocation = gpu.allocator()?.allocate(&AllocationCreateDesc {
            name,
            requirements,
            location,
            linear: true,
            allocation_scheme: AllocationScheme::GpuAllocatorManaged,
        })?;
        // SAFETY: the allocation satisfies the buffer's requirements, is not
        // bound to anything else, and is freed only after the buffer.
        unsafe {
            gpu.device.bind_buffer_memory(
                handle,
                buffer.allocation.memory(),
                buffer.allocation.offset(),
            )?;
        }
        Ok(buffer)
    }

    /// Creates a buffer the CPU can write to at any time.
    pub(crate) fn cpu_writable(
        gpu: &Arc<Gpu>,
        name: &str,
        size: usize,
        usage: vk::BufferUsageFlags,
    ) -> Result<Self, RenderError> {
        Self::new(gpu, name, size, usage, MemoryLocation::CpuToGpu)
    }

    /// Creates a buffer the graphics card writes to and the CPU reads back,
    /// and may also write.
    pub(crate) fn cpu_readable(
        gpu: &Arc<Gpu>,
        name: &str,
        size: usize,
        usage: vk::BufferUsageFlags,
    ) -> Result<Self, RenderError> {
        Self::new(gpu, name, size, usage, MemoryLocation::GpuToCpu)
    }

    /// Creates a buffer in the graphics card's own memory, filled with
    /// `bytes`. Blocks until the copy is done.
    pub(crate) fn device_local(
        gpu: &Arc<Gpu>,
        upload_pool: vk::CommandPool,
        name: &str,
        bytes: &[u8],
        usage: vk::BufferUsageFlags,
    ) -> Result<Self, RenderError> {
        let mut staging =
            Self::cpu_writable(gpu, name, bytes.len(), vk::BufferUsageFlags::TRANSFER_SRC)?;
        staging.write(bytes)?;
        let buffer = Self::new(
            gpu,
            name,
            bytes.len(),
            usage | vk::BufferUsageFlags::TRANSFER_DST,
            MemoryLocation::GpuOnly,
        )?;
        let region = vk::BufferCopy::default().size(
            vk::DeviceSize::try_from(bytes.len()).map_err(|_| RenderError::ResourceTooLarge)?,
        );
        gpu.run_commands(upload_pool, |commands| {
            // SAFETY: both buffers are alive, at least `region.size` bytes
            // long, and created with the matching transfer usage.
            unsafe {
                gpu.device
                    .cmd_copy_buffer(commands, staging.handle, buffer.handle, &[region]);
            }
        })?;
        Ok(buffer)
    }

    /// Copies `bytes` to the start of a CPU-writable buffer.
    pub(crate) fn write(&mut self, bytes: &[u8]) -> Result<(), RenderError> {
        self.allocation
            .mapped_slice_mut()
            .ok_or(RenderError::MemoryNotMapped)?
            .get_mut(..bytes.len())
            .ok_or(RenderError::ResourceTooLarge)?
            .copy_from_slice(bytes);
        Ok(())
    }

    /// The first `length` bytes of a buffer the CPU can read.
    pub(crate) fn read(&self, length: usize) -> Result<&[u8], RenderError> {
        self.allocation
            .mapped_slice()
            .ok_or(RenderError::MemoryNotMapped)?
            .get(..length)
            .ok_or(RenderError::ResourceTooLarge)
    }

    /// The Vulkan handle of the buffer.
    pub(crate) fn handle(&self) -> vk::Buffer {
        self.handle
    }

    /// Where the buffer starts in the graphics card's address space. The
    /// buffer must have been created for `SHADER_DEVICE_ADDRESS`.
    pub(crate) fn device_address(&self) -> vk::DeviceAddress {
        let info = vk::BufferDeviceAddressInfo::default().buffer(self.handle);
        // SAFETY: the buffer belongs to this device, whose buffer device
        // address feature is enabled, and callers created it with that usage.
        unsafe { self.gpu.device.get_buffer_device_address(&info) }
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        // SAFETY: the buffer belongs to this device and the renderer waits
        // for the device to be idle before dropping resources.
        unsafe { self.gpu.device.destroy_buffer(self.handle, None) };
        free_allocation(&self.gpu, std::mem::take(&mut self.allocation));
    }
}

/// Returns memory to the allocator. Failures are logged: this runs while
/// dropping, where nothing more can be done about them.
pub(crate) fn free_allocation(gpu: &Gpu, allocation: Allocation) {
    if allocation.is_null() {
        return;
    }
    let freed = gpu
        .allocator()
        .and_then(|mut allocator| Ok(allocator.free(allocation)?));
    if let Err(error) = freed {
        tracing::error!("could not release graphics memory: {error}");
    }
}
