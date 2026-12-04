use windows::core::Interface;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGIOutput1, IDXGIOutputDuplication};

pub struct D3dContext {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
}

impl D3dContext {
    pub fn new() -> Result<Self, String> {
        unsafe {
            let mut device: Option<ID3D11Device> = None;
            let mut context: Option<ID3D11DeviceContext> = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                None,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
            .map_err(|e| format!("D3D11CreateDevice failed: {}", e))?;

            let device = device.ok_or_else(|| "Failed to initialize ID3D11Device".to_string())?;
            let context =
                context.ok_or_else(|| "Failed to initialize ID3D11DeviceContext".to_string())?;

            Ok(Self { device, context })
        }
    }

    pub fn create_duplication(&self) -> Result<(IDXGIOutputDuplication, u32, u32), String> {
        unsafe {
            let dxgi_device: IDXGIDevice = self
                .device
                .cast()
                .map_err(|e| format!("Cast IDXGIDevice failed: {}", e))?;
            let adapter = dxgi_device
                .GetAdapter()
                .map_err(|e| format!("GetAdapter failed: {}", e))?;
            let output = adapter
                .EnumOutputs(0)
                .map_err(|e| format!("EnumOutputs(0) failed: {}", e))?;
            let desc = output
                .GetDesc()
                .map_err(|e| format!("IDXGIOutput::GetDesc failed: {}", e))?;
            let width = (desc.DesktopCoordinates.right - desc.DesktopCoordinates.left).max(2) as u32;
            let height =
                (desc.DesktopCoordinates.bottom - desc.DesktopCoordinates.top).max(2) as u32;

            let output1: IDXGIOutput1 = output
                .cast()
                .map_err(|e| format!("Cast IDXGIOutput1 failed: {}", e))?;
            let duplication = output1
                .DuplicateOutput(&self.device)
                .map_err(|e| format!("DuplicateOutput failed: {}", e))?;

            Ok((duplication, width & !1, height & !1))
        }
    }
}
