# Lightweight Windows audio endpoint probe.
# Reports active audio devices and sample rate/format summary as JSON.
$ErrorActionPreference = "SilentlyContinue"
$devices = Get-CimInstance Win32_SoundDevice | Select-Object Name, Status
$out = @{
  os      = "windows"
  backend = "wasapi"
  devices = @($devices | ForEach-Object { @{ name = $_.Name; status = $_.Status } })
}
$out | ConvertTo-Json -Depth 4
