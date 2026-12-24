//! Finding the Windows endpoint of a Device.

use super::*;

/// An audio endpoint's device instance path (PKEY_Device_InstanceId's endpoint
/// counterpart, {b3f8fa53-0004-438e-9003-51a46e139bfc},2): for a Pattie endpoint,
/// `...PATTIE\ENDPOINT\...&<Device ID>`.
const PKEY_ENDPOINT_DEVICE_INSTANCE: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xb3f8fa53_0004_438e_9003_51a46e139bfc),
    pid: 2,
};

/// Finds the active endpoint for a Device, waiting while Windows sets it up (the
/// first one after a driver install takes several seconds).
///
/// Matched by the endpoint's device instance path, which ends in the circuit
/// device's stable instance ID (`&M<hex>` / `&S<hex>`, from kind, name and
/// format). The name is a fallback.
pub(super) fn find_endpoint(
    flow: EDataFlow,
    name: &str,
    kind: Kind,
    format: DeviceFormat,
) -> Result<IMMDevice, String> {
    let instance_suffix = format!(
        "&{}",
        pattie::stable_id(kind, name, format.rate, format.channels)
    );
    let name_suffixes = [format!("({name})"), format!("- {name})")];
    let deadline = Instant::now() + Duration::from_secs(30);
    let started = Instant::now();
    loop {
        for (device, store) in active_endpoints(flow)? {
            let friendly = text(&store, &PKEY_Device_FriendlyName).unwrap_or_default();
            let instance = text(&store, &PKEY_ENDPOINT_DEVICE_INSTANCE)
                .unwrap_or_default()
                .to_uppercase();
            let by_instance =
                instance.contains(r"PATTIE\ENDPOINT\") && instance.ends_with(&instance_suffix);
            let by_name = name_suffixes.iter().any(|s| friendly.ends_with(s.as_str()));
            if by_instance || (instance.is_empty() && by_name) {
                println!(
                    "endpoint \"{friendly}\" ({}) found after {:.1} s",
                    if by_instance {
                        instance.as_str()
                    } else {
                        "matched by name"
                    },
                    started.elapsed().as_secs_f32()
                );
                return Ok(device);
            }
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "no active endpoint {instance_suffix} (\"{name}\") after 30 s"
            ));
        }
        #[expect(
            clippy::disallowed_methods,
            reason = "a coarse poll while Windows sets the endpoint up; no audio flows yet"
        )]
        thread::sleep(Duration::from_millis(250));
    }
}

/// Every active endpoint that plays (`eRender`) or records (`eCapture`), with
/// its properties.
pub(super) fn active_endpoints(
    flow: EDataFlow,
) -> Result<Vec<(IMMDevice, IPropertyStore)>, String> {
    // SAFETY: standard COM calls on objects this function owns.
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|e| format!("device enumerator: {e}"))?;
        let devices = enumerator
            .EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)
            .map_err(|e| format!("enumerate endpoints: {e}"))?;
        let readable = |i| {
            let device = devices.Item(i).ok()?;
            let store = device.OpenPropertyStore(STGM_READ).ok()?;
            Some((device, store))
        };
        Ok((0..devices.GetCount().unwrap_or(0))
            .filter_map(readable)
            .collect())
    }
}

/// An endpoint's property as text; None if it can't be read.
pub(super) fn text(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<String> {
    // SAFETY: standard COM calls; the string is ours to free, and copied first.
    unsafe {
        let value = store.GetValue(key).ok()?;
        let text = PropVariantToStringAlloc(&value).ok()?;
        let string = text.to_string().unwrap_or_default();
        CoTaskMemFree(Some(text.0 as _));
        Some(string)
    }
}
