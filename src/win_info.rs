#![allow(dead_code, unused)]

use std::fmt::Display;

use windows::Win32::System::Performance::{
    PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE,
    PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA, PdhAddEnglishCounterW, PdhCloseQuery,
    PdhCollectQueryData, PdhGetFormattedCounterArrayW, PdhOpenQueryW,
};
use windows::Win32::System::SystemInformation::{
    GetNativeSystemInfo, GlobalMemoryStatusEx, MEMORYSTATUSEX, PROCESSOR_ARCHITECTURE,
    PROCESSOR_ARCHITECTURE_AMD64, PROCESSOR_ARCHITECTURE_ARM, PROCESSOR_ARCHITECTURE_ARM64,
    PROCESSOR_ARCHITECTURE_IA64, PROCESSOR_ARCHITECTURE_INTEL, SYSTEM_INFO,
};

#[derive(Debug, Clone, Copy)]
pub struct ProcessorArch(pub PROCESSOR_ARCHITECTURE);

impl ProcessorArch {
    pub fn name(&self) -> &'static str {
        match self.0 {
            PROCESSOR_ARCHITECTURE_INTEL => "x86",
            PROCESSOR_ARCHITECTURE_ARM => "ARM",
            PROCESSOR_ARCHITECTURE_IA64 => "Intel Itanium-based",
            PROCESSOR_ARCHITECTURE_AMD64 => "x64 (AMD or Intel)",
            PROCESSOR_ARCHITECTURE_ARM64 => "ARM64",
            _ => "Unknown",
        }
    }
}

impl Display for ProcessorArch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

pub struct GetInfo {
    pub cpu_logic_cores: u32,
    pub architecture: ProcessorArch,
}

impl GetInfo {
    pub fn new() -> Self {
        let mut info = SYSTEM_INFO::default();

        unsafe {
            GetNativeSystemInfo(&mut info);
        }
        let processor_arch = unsafe { info.Anonymous.Anonymous.wProcessorArchitecture };

        Self {
            cpu_logic_cores: info.dwNumberOfProcessors,
            architecture: ProcessorArch(processor_arch),
        }
    }
}

pub fn physical_memory() -> Option<(u64, u64)> {
    let mut memory = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };

    unsafe { GlobalMemoryStatusEx(&mut memory) }.ok()?;
    Some((memory.ullTotalPhys, memory.ullAvailPhys))
}

#[derive(Default, PartialEq)]
pub struct CpuUsage {
    pub total: Option<u8>,
    pub logical_processors: Vec<Option<u8>>,
}

pub struct CpuSampler {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
}

impl CpuSampler {
    pub fn new() -> Option<Self> {
        let mut query = PDH_HQUERY::default();
        if unsafe { PdhOpenQueryW(windows::core::PCWSTR::null(), 0, &mut query) } != 0 {
            return None;
        }

        let mut sampler = Self {
            query,
            counter: PDH_HCOUNTER::default(),
        };
        let path = windows::core::w!(r"\Processor Information(*)\% Processor Time");
        if unsafe { PdhAddEnglishCounterW(query, path, 0, &mut sampler.counter) } != 0
            || unsafe { PdhCollectQueryData(query) } != 0
        {
            return None;
        }
        Some(sampler)
    }

    pub fn sample(&self) -> Option<CpuUsage> {
        if unsafe { PdhCollectQueryData(self.query) } != 0 {
            return None;
        }

        let mut bytes = 0;
        let mut count = 0;
        let status = unsafe {
            PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut bytes, &mut count, None)
        };
        if status != PDH_MORE_DATA {
            return None;
        }

        // PDH writes both the aligned item array and its UTF-16 names into this buffer.
        let item_size = std::mem::size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>();
        let mut items =
            vec![PDH_FMT_COUNTERVALUE_ITEM_W::default(); (bytes as usize).div_ceil(item_size)];
        let status = unsafe {
            PdhGetFormattedCounterArrayW(
                self.counter,
                PDH_FMT_DOUBLE,
                &mut bytes,
                &mut count,
                Some(items.as_mut_ptr()),
            )
        };
        if status != 0 {
            return None;
        }

        let mut total = None;
        let mut processors = Vec::new();
        for item in &items[..count as usize] {
            let Ok(name) = (unsafe { item.szName.to_string() }) else {
                continue;
            };
            let usage = match item.FmtValue.CStatus {
                PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA => {
                    let value = unsafe { item.FmtValue.Anonymous.doubleValue };
                    value
                        .is_finite()
                        .then(|| value.clamp(0.0, 100.0).round() as u8)
                }
                _ => None,
            };
            if name == "_Total" {
                total = usage;
            } else if let Some((node, processor)) = name.split_once(',')
                && let (Ok(node), Ok(processor)) = (node.parse::<u32>(), processor.parse::<u32>())
            {
                processors.push(((node, processor), usage));
            }
        }
        processors.sort_unstable_by_key(|&(id, _)| id);
        Some(CpuUsage {
            total,
            logical_processors: processors.into_iter().map(|(_, usage)| usage).collect(),
        })
    }
}

impl Drop for CpuSampler {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.query) };
    }
}
