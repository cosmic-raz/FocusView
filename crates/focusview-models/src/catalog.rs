use crate::Result;
/// Exact package used by the pinned C# project. Its two selected DLLs retain
/// their independent pins; acquiring it does not activate DirectML or inference.
pub const RUNTIME_PACKAGE: Artifact = Artifact {
    name: "microsoft.ml.onnxruntime.directml.1.24.4.nupkg",
    bytes: 12_458_649,
    sha256: "57E9F11B73437BEF7A309496135D4C1F96B1A8E9DDBA60013FA27BFC1D788681",
    url: "https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime.directml/1.24.4/microsoft.ml.onnxruntime.directml.1.24.4.nupkg",
};
pub fn runtime_pins() -> Result<[FilePin; 2]> {
    Ok([
        FilePin::new(
            "onnxruntime.dll",
            17_328_152,
            "E7EEDEC6A6F26DC39DC948276A75EF6D2BEE3FFF944D874CEED0BBD3B97BFF40",
        )?,
        FilePin::new(
            "onnxruntime_providers_shared.dll",
            22_040,
            "265C8DAF29637CB259CAC8BE9F08F2CD45F3883F0F0E4949CBFDDD5B4CBEC3B6",
        )?,
    ])
}
pub const CLIP_REVISION: &str = "6ef1ebc8b0766a7a8d11b146462c99cdf74dd22d";
#[derive(Clone, Copy, Debug)]
pub struct Artifact {
    pub name: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
    pub url: &'static str,
}
/// Unmodified Apache-2.0 IS-Net artifact pinned by the authoritative C# reference.
pub const SUBJECT: Artifact = Artifact {
    name: "isnet-general-use.onnx",
    bytes: 176_213_804,
    sha256: "4C56BBC21588459DDA11EFBA5A4A8EE163969DA109AE170FB1988C1C2EA4A90A",
    url: "https://huggingface.co/x-Liola-x/isnet-general-use-onnx/resolve/892a1bf4b12e74aa38a5e0d5e1e28ab9748beaed/isnet-general-use.onnx?download=true",
};
/// Unmodified BSD-3-Clause Real-ESRGAN x2 artifact pinned by the C# reference.
pub const UPSCALE: Artifact = Artifact {
    name: "real_esrgan_x2.onnx",
    bytes: 67_073_434,
    sha256: "7115BA92E8A1BFA63D68558EF006EF3D91273A068D321B1439F8BB1C9179002C",
    url: "https://huggingface.co/SceneWorks/real-esrgan-onnx/resolve/09f741bac80a246b407da3ee902bf5f3291b602f/real_esrgan_x2.onnx?download=true",
};
pub const CLIP: [Artifact; 4] = [
    Artifact {
        name: "clip_text_quantized.onnx",
        bytes: 64_504_507,
        sha256: "73BAAB855D406190DA9FAA498CFEDF65F15CF309F4CC7385B7B032E6D08E5C3A",
        url: "https://huggingface.co/Xenova/clip-vit-base-patch32/resolve/6ef1ebc8b0766a7a8d11b146462c99cdf74dd22d/onnx/text_model_quantized.onnx?download=true",
    },
    Artifact {
        name: "clip_vision_quantized.onnx",
        bytes: 89_117_001,
        sha256: "583FD1110A514667812FEE7D684952AAF82A99B959760C8D7DCA7E0AB9839299",
        url: "https://huggingface.co/Xenova/clip-vit-base-patch32/resolve/6ef1ebc8b0766a7a8d11b146462c99cdf74dd22d/onnx/vision_model_quantized.onnx?download=true",
    },
    Artifact {
        name: "clip_merges.txt",
        bytes: 524_619,
        sha256: "9FD691F7C8039210E0FCED15865466C65820D09B63988B0174BFE25DE299051A",
        url: "https://huggingface.co/Xenova/clip-vit-base-patch32/resolve/6ef1ebc8b0766a7a8d11b146462c99cdf74dd22d/merges.txt?download=true",
    },
    Artifact {
        name: "clip_vocab.json",
        bytes: 862_328,
        sha256: "5047B556CE86CCAF6AA22B3FFCCFC52D391EA4ACCDAB9C2F2407DA5B742D4363",
        url: "https://huggingface.co/Xenova/clip-vit-base-patch32/resolve/6ef1ebc8b0766a7a8d11b146462c99cdf74dd22d/vocab.json?download=true",
    },
];
/// Unmodified Apache-2.0 OpenCV LaMa artifact pinned by the C# reference.
pub const ERASE: Artifact = Artifact {
    name: "inpainting_lama_2025jan.onnx",
    bytes: 92_591_623,
    sha256: "7DF918AC3921D3DAF0AAE1D219776CF0DC4E4935F035AF81841B40ADCF74FDF2",
    url: "https://huggingface.co/opencv/inpainting_lama/resolve/aee6d22f0a13e5e35af1c9a1c3afd62841fc6f3f/inpainting_lama_2025jan.onnx?download=true",
};
impl Artifact {
    pub fn pin(self) -> Result<FilePin> {
        FilePin::new(self.name, self.bytes, self.sha256)
    }
    pub fn manifest(self) -> Result<Manifest> {
        Manifest::new(self.name, self.bytes, self.sha256, self.url)
    }
}
#[derive(Clone, Debug)]
pub struct Manifest {
    pin: FilePin,
    url: url::Url,
}
/// A materialized file pin, also usable for a vendor package's extracted member.
/// It intentionally has no misleading direct-download URL for archive members.
#[derive(Clone, Debug)]
pub struct FilePin {
    name: String,
    bytes: u64,
    sha256: [u8; 32],
}
impl FilePin {
    pub fn new(name: &str, bytes: u64, sha256: &str) -> Result<Self> {
        if name.is_empty()
            || name.len() > 200
            || name.starts_with('.')
            || name.ends_with('.')
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        {
            return Err("Model artifact needs one plain file name.".into());
        }
        let stem = name.split('.').next().unwrap().to_ascii_uppercase();
        if ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str())
            || (stem.len() == 4
                && (stem.starts_with("COM") || stem.starts_with("LPT"))
                && matches!(stem.as_bytes()[3], b'1'..=b'9'))
        {
            return Err("Reserved model artifact file name.".into());
        }
        if bytes == 0 || bytes > 1024 * 1024 * 1024 {
            return Err("Model artifact exceeds the 1 byte–1 GiB budget.".into());
        }
        if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("Model artifact needs a SHA256 pin.".into());
        }
        let mut hash = [0; 32];
        for (i, out) in hash.iter_mut().enumerate() {
            *out = u8::from_str_radix(&sha256[i * 2..i * 2 + 2], 16).map_err(|e| e.to_string())?;
        }
        Ok(Self {
            name: name.into(),
            bytes,
            sha256: hash,
        })
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn bytes(&self) -> u64 {
        self.bytes
    }
    pub fn sha256(&self) -> [u8; 32] {
        self.sha256
    }
}
impl Manifest {
    pub fn new(name: &str, bytes: u64, sha256: &str, download: &str) -> Result<Self> {
        let pin = FilePin::new(name, bytes, sha256)?;
        let url = url::Url::parse(download).map_err(|e| e.to_string())?;
        if url.scheme() != "https"
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
        {
            return Err(
                "Model downloads need an absolute HTTPS URL without credentials or fragment."
                    .into(),
            );
        }
        Ok(Self { pin, url })
    }
    pub fn url(&self) -> &str {
        self.url.as_str()
    }
}
impl std::ops::Deref for Manifest {
    type Target = FilePin;
    fn deref(&self) -> &FilePin {
        &self.pin
    }
}
impl From<Manifest> for FilePin {
    fn from(manifest: Manifest) -> Self {
        manifest.pin
    }
}
