param([switch]$SemAbrir, [switch]$HardwareJson)
$ErrorActionPreference = 'Stop'

function Read-ComputerClass($Name) {
    try { Get-CimInstance -ClassName $Name -ErrorAction Stop }
    catch { if (!$HardwareJson) { Write-Warning "Dados indisponiveis: $Name" } }
}

$processors = @(Read-ComputerClass Win32_Processor)
$ram = (Read-ComputerClass Win32_PhysicalMemory | Measure-Object -Property Capacity -Sum).Sum
if (!$ram) { $ram = (Read-ComputerClass Win32_ComputerSystem).TotalPhysicalMemory }
$os = Read-ComputerClass Win32_OperatingSystem | Select-Object -First 1
$adapters = @(foreach ($gpu in @(Read-ComputerClass Win32_VideoController)) {
    $vram = $null
    if ($gpu.PNPDeviceID) {
        $device = Get-ItemProperty -LiteralPath ("HKLM:\SYSTEM\CurrentControlSet\Enum\" + $gpu.PNPDeviceID) -ErrorAction SilentlyContinue
        if ($device.Driver) {
            $driver = Get-ItemProperty -LiteralPath ("HKLM:\SYSTEM\CurrentControlSet\Control\Class\" + $device.Driver) -ErrorAction SilentlyContinue
            $vram = $driver.'HardwareInformation.qwMemorySize'
        }
    }
    # Win32_VideoController.AdapterRAM wraps around 4 GiB on modern cards.
    [ordered]@{ name = $gpu.Name; vramBytes = $vram }
})
$hardware = [ordered]@{
    processor = (@($processors | ForEach-Object { $_.Name.Trim() } | Select-Object -Unique) -join ', ')
    cores = ($processors | Measure-Object NumberOfCores -Sum).Sum
    threads = ($processors | Measure-Object NumberOfLogicalProcessors -Sum).Sum
    ramBytes = $ram
    windows = $os.Caption
    build = $os.BuildNumber
    adapters = $adapters
    partial = [bool](!$processors.Count -or !$ram -or !$os -or !$adapters.Count -or @($adapters | Where-Object { !$_.vramBytes }).Count)
}
$json = $hardware | ConvertTo-Json -Depth 4 -Compress
if ($HardwareJson) {
    [Console]::OutputEncoding = [Text.Encoding]::UTF8
    $json
    return
}
$folder = Join-Path $env:LOCALAPPDATA 'MotorPC\Preview'
New-Item -ItemType Directory -Path $folder -Force | Out-Null
$html = [IO.File]::ReadAllText((Join-Path $PSScriptRoot 'index.html'))
$base = [uri]($PSScriptRoot.TrimEnd('\') + '\')
$html = $html.Replace('<head>', '<head><base href="' + [Net.WebUtility]::HtmlEncode($base.AbsoluteUri) + '">')
$embedded = '<script id="motor-hardware-data" type="application/json">' + ($json.Replace('<', '\u003c')) + '</script>'
$html = $html.Replace('<!-- MOTOR_PC_HARDWARE -->', $embedded)
$file = Join-Path $folder 'index.html'
[IO.File]::WriteAllText($file, $html, [Text.UTF8Encoding]::new($false))
if ($SemAbrir) { $file } else { Start-Process -FilePath $file }
