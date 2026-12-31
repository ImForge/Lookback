use std::sync::Arc;

use windows::{
    Win32::Graphics::{
        Direct3D::{D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, Fxc::D3DCompile, ID3DBlob},
        Direct3D11::*,
        Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
    },
    core::{PCSTR, s},
};

use crate::{Gpu, Result};

const SHADERS: &str = include_str!("tone_map.hlsl");

/// Turns HDR pictures into normal ones, on the graphics card.
pub struct ToneMapper {
    gpu: Gpu,
    /// Collects the steps for one picture, which then run as one. The normal
    /// context is shared with the encoder, which could get in between.
    steps: ID3D11DeviceContext,
    corners: ID3D11VertexShader,
    tone_map: ID3D11PixelShader,
    settings: ID3D11Buffer,
    textures: Vec<Output>,
}

struct Output {
    texture: ID3D11Texture2D,
    view: ID3D11RenderTargetView,
    size: (u32, u32),
    in_use: InUse,
}

/// While a clone of this exists, its texture is not drawn over.
pub type InUse = Arc<()>;

impl ToneMapper {
    /// `white` is how bright white is in normal programs, where 1 is 80 nits.
    pub fn new(gpu: &Gpu, white: f32) -> Result<Self> {
        let device = gpu.device();
        // The size of these buffers must be a multiple of 16 bytes.
        let values = [1.0 / white, 0.0, 0.0, 0.0];
        let about = D3D11_BUFFER_DESC {
            ByteWidth: size_of_val(&values) as u32,
            Usage: D3D11_USAGE_IMMUTABLE,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            ..Default::default()
        };
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: values.as_ptr().cast(),
            ..Default::default()
        };
        let (mut steps, mut corners, mut tone_map, mut settings) = (None, None, None, None);
        // SAFETY: all pointers are to live values, and `values` is as large as
        // `about` says.
        unsafe {
            device.CreateDeferredContext(0, Some(&mut steps))?;
            let code = compile(s!("corners"), s!("vs_4_0"))?;
            device.CreateVertexShader(bytes(&code), None, Some(&mut corners))?;
            let code = compile(s!("tone_map"), s!("ps_4_0"))?;
            device.CreatePixelShader(bytes(&code), None, Some(&mut tone_map))?;
            device.CreateBuffer(&about, Some(&data), Some(&mut settings))?;
        }
        const SET: &str = "set when the call succeeds";
        Ok(Self {
            gpu: gpu.clone(),
            steps: steps.expect(SET),
            corners: corners.expect(SET),
            tone_map: tone_map.expect(SET),
            settings: settings.expect(SET),
            textures: Vec::new(),
        })
    }

    /// Returns a normal copy of the top left `size` pixels of `picture`.
    pub fn map(
        &mut self,
        picture: &ID3D11Texture2D,
        size: (u32, u32),
    ) -> Result<(ID3D11Texture2D, InUse)> {
        self.textures.retain(|output| output.size == size);
        let free = |output: &Output| Arc::strong_count(&output.in_use) == 1;
        let index = match self.textures.iter().position(free) {
            Some(index) => index,
            None => {
                self.textures.push(self.output(size)?);
                self.textures.len() - 1
            }
        };
        let output = &self.textures[index];

        let area = D3D11_VIEWPORT {
            Width: size.0 as f32,
            Height: size.1 as f32,
            MaxDepth: 1.0,
            ..Default::default()
        };
        let steps = &self.steps;
        // SAFETY: all objects belong to the same device, and the pointers are
        // to live values. Finishing the list also clears `steps`.
        unsafe {
            let mut view = None;
            self.gpu
                .device()
                .CreateShaderResourceView(picture, None, Some(&mut view))?;
            steps.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            steps.VSSetShader(&self.corners, None);
            steps.RSSetViewports(Some(&[area]));
            steps.PSSetShader(&self.tone_map, None);
            steps.PSSetConstantBuffers(0, Some(&[Some(self.settings.clone())]));
            steps.PSSetShaderResources(0, Some(&[view]));
            steps.OMSetRenderTargets(Some(&[Some(output.view.clone())]), None);
            steps.Draw(3, 0);
            let mut list = None;
            steps.FinishCommandList(false, Some(&mut list))?;
            let list = list.expect("set when the call succeeds");
            self.gpu.context().ExecuteCommandList(&list, true);
        }
        Ok((output.texture.clone(), output.in_use.clone()))
    }

    fn output(&self, size: (u32, u32)) -> Result<Output> {
        let about = D3D11_TEXTURE2D_DESC {
            Width: size.0,
            Height: size.1,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            ..Default::default()
        };
        let (mut texture, mut view) = (None, None);
        // SAFETY: all pointers are to live values.
        let texture = unsafe {
            let device = self.gpu.device();
            device.CreateTexture2D(&about, None, Some(&mut texture))?;
            let texture = texture.expect("set when the call succeeds");
            device.CreateRenderTargetView(&texture, None, Some(&mut view))?;
            texture
        };
        Ok(Output {
            texture,
            view: view.expect("set when the call succeeds"),
            size,
            in_use: InUse::default(),
        })
    }
}

/// The compiler is a part of Windows. This takes a few milliseconds.
fn compile(function: PCSTR, version: PCSTR) -> Result<ID3DBlob> {
    let mut code = None;
    // SAFETY: the text is as long as the size says, and the output pointer is
    // valid.
    unsafe {
        D3DCompile(
            SHADERS.as_ptr().cast(),
            SHADERS.len(),
            None,
            None,
            None,
            function,
            version,
            0,
            0,
            &mut code,
            None,
        )?;
    }
    Ok(code.expect("set when the call succeeds"))
}

fn bytes(code: &ID3DBlob) -> &[u8] {
    // SAFETY: the blob owns this many bytes for as long as it lives, and nobody
    // changes them.
    unsafe {
        std::slice::from_raw_parts(
            code.GetBufferPointer().cast_const().cast(),
            code.GetBufferSize(),
        )
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R32G32B32A32_FLOAT;

    use super::*;

    /// A picture of one row, with these colours.
    fn picture(gpu: &Gpu, colours: &[[f32; 3]]) -> ID3D11Texture2D {
        let pixels: Vec<_> = colours.iter().map(|&[r, g, b]| [r, g, b, 1.0]).collect();
        let about = D3D11_TEXTURE2D_DESC {
            Width: pixels.len() as u32,
            Height: 1,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            ..Default::default()
        };
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: pixels.as_ptr().cast(),
            SysMemPitch: size_of_val(&pixels[..]) as u32,
            ..Default::default()
        };
        let mut texture = None;
        // SAFETY: `pixels` holds the one row that `about` and `data` describe.
        unsafe {
            gpu.device()
                .CreateTexture2D(&about, Some(&data), Some(&mut texture))
                .unwrap();
        }
        texture.unwrap()
    }

    /// The red, green and blue of every pixel.
    fn read(gpu: &Gpu, texture: &ID3D11Texture2D, count: usize) -> Vec<[u8; 3]> {
        let pixels = |data: &[u8], _| {
            let pixels = data.as_chunks::<4>().0[..count].iter();
            pixels.map(|&[b, g, r, _]| [r, g, b]).collect()
        };
        gpu.read_texture(texture, pixels).unwrap()
    }

    #[test]
    fn keeps_normal_colours_and_the_detail_in_bright_ones() {
        let gpu = Gpu::new().unwrap();
        // White is 200 nits here, so these are 0, 100, 40, 200, 600, 2000 and
        // 600 nits, and a green that is too strong for normal screens.
        let colours = [
            [0.0; 3],
            [1.25; 3],
            [0.5, 0.0, 0.0],
            [2.5; 3],
            [7.5; 3],
            [25.0; 3],
            [7.5, 3.75, 0.0],
            [-0.5, 1.25, -0.1],
        ];
        let source = picture(&gpu, &colours);
        let mut mapper = ToneMapper::new(&gpu, 2.5).unwrap();
        let size = (colours.len() as u32, 1);
        let (texture, _in_use) = mapper.map(&source, size).unwrap();
        let result = read(&gpu, &texture, colours.len());
        println!("{result:?}");

        let near = |value: u8, expected: u8| value.abs_diff(expected) <= 1;
        assert_eq!(result[0], [0; 3]);
        assert!(near(result[1][0], 188), "half the light is 188 in sRGB");
        assert!(near(result[2][0], 124) && result[2][1] == 0);
        // Brighter stays brighter, up to the end.
        let [white, bright, brightest] = [result[3][0], result[4][0], result[5][0]];
        assert!((240..250).contains(&white));
        assert!(white < bright && bright < brightest);
        // Orange stays orange: green has half the light of red.
        let light = |value: u8| (f32::from(value) / 255.0).powf(2.2);
        let ratio = light(result[6][1]) / light(result[6][0]);
        assert!((0.47..0.53).contains(&ratio), "{ratio}");
        assert!(result[7][0] == 0 && near(result[7][1], 188) && result[7][2] == 0);
    }

    #[test]
    fn pictures_that_are_in_use_are_not_drawn_over() {
        let gpu = Gpu::new().unwrap();
        let (dark, light) = (picture(&gpu, &[[0.0; 3]]), picture(&gpu, &[[0.5; 3]]));
        let mut mapper = ToneMapper::new(&gpu, 1.0).unwrap();
        let (first, in_use) = mapper.map(&dark, (1, 1)).unwrap();
        let (second, _) = mapper.map(&light, (1, 1)).unwrap();
        assert_eq!(read(&gpu, &first, 1), [[0; 3]]);
        assert_eq!(read(&gpu, &second, 1), [[188; 3]]);
        drop(in_use);
        for _ in 0..5 {
            mapper.map(&light, (1, 1)).unwrap();
        }
        assert_eq!(mapper.textures.len(), 2);
    }
}
