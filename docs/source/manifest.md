# Manifest System

The manifest API accepts the LocalCraft JSON envelope (`pack.name`, `pack.manifest.files`, and optional `pack.client`) and the versioned Open Launcher format. LocalCraft file hashes are recognized by encoded length: 40 hexadecimal characters use SHA-1 and 64 use SHA-256. Other lengths fail validation.

```rust,no_run
use open_launcher::manifest::{Manifest, validate_manifest, verify_manifest, plan_update};
use std::path::Path;

# async fn example() -> Result<(), Box<dyn std::error::Error>> {
let manifest = Manifest::from_file("manifest.json").await?;
validate_manifest(&manifest)?;
let report = verify_manifest(&manifest, Path::new("./game")).await?;
let plan = plan_update(&manifest, None, Path::new("./game"), true, false).await?;
# let _ = (report, plan);
# Ok(())
# }
```

Verification reports valid, missing, changed, and extra files. Update planning emits `Download`, `Replace`, `Delete`, or `Skip` decisions. The planner does not perform downloads or apply a plan. ZIP import uses the Core extraction limits and requires the caller to identify the manifest path within the archive; an existing destination is not overwritten.

The `client.game` values are metadata for the application. This library does not install Java or mod loaders. Export to LocalCraft retains representable fields and stored legacy extras.
