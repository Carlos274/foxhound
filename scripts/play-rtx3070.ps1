param(
    [Parameter(Mandatory)][string]$Game,
    [Parameter(Mandatory)][string]$Streamline,
    [Parameter(Mandatory)][string]$FidelityFX,
    [switch]$PrepareOnly
)

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$runner = Join-Path $repo 'victory.exe'
if (!(Test-Path -LiteralPath $runner -PathType Leaf)) {
    $runner = Join-Path $repo 'target\dist\victory.exe'
}
if (!(Test-Path -LiteralPath $runner -PathType Leaf)) {
    throw 'Extraia o pacote Windows inteiro ou compile o motor com o perfil dist.'
}
$Game = (Resolve-Path -LiteralPath $Game).Path
if (Test-Path -LiteralPath $Game -PathType Container) {
    $Game = Join-Path $Game 'game_scarlett_master.exe'
}
if ((Get-FileHash -LiteralPath $Game -Algorithm SHA256).Hash -ne 'E95020B2FA4A721DB3DF59FDECF75621730AC559D8835252F6C3B658D5A08993') {
    throw 'O executavel do jogo difere da versao testada. Este perfil usa um endereco de LOD especifico dessa versao.'
}
$Streamline = (Resolve-Path -LiteralPath $Streamline).Path
$FidelityFX = (Resolve-Path -LiteralPath $FidelityFX).Path
if (!(Test-Path -LiteralPath (Join-Path $Streamline 'sl.interposer.dll') -PathType Leaf)) {
    $Streamline = Join-Path $Streamline 'bin\x64'
}
if (!(Test-Path -LiteralPath (Join-Path $Streamline 'sl.interposer.dll') -PathType Leaf)) {
    throw 'A pasta do Streamline deve conter sl.interposer.dll em bin\x64.'
}
foreach ($dll in 'amd_fidelityfx_loader_dx12.dll', 'amd_fidelityfx_framegeneration_dx12.dll') {
    if (!(Test-Path -LiteralPath (Join-Path $FidelityFX $dll) -PathType Leaf)) {
        throw "DLL ausente no FidelityFX: $dll"
    }
}

$env:VICTORY_CACHE_DIR = Join-Path $env:LOCALAPPDATA 'Foxhound-RTX3070\cache'
$env:VICTORY_DATA_DIR = Join-Path $env:LOCALAPPDATA 'Foxhound-RTX3070\data'
$env:VICTORY_STREAMLINE_DIR = $Streamline
$env:VICTORY_FIDELITYFX_DIR = $FidelityFX
$env:VICTORY_SETTINGS_SET = 'd4:3f19999a'
$env:VICTORY_AMBIENT = '0.8'
$env:VICTORY_AMBIENT_AIR = '1.5'
$env:VICTORY_AMBIENT_SPECULAR = '1'
$env:VICTORY_ASK_FIRST = '0'
$env:VICTORY_WIDE_THREADS = '6'
$env:VICTORY_WIDE_SPIN = '25'
$env:VICTORY_CARD_AWAKE = '1'
$env:VICTORY_CARD_BUFFERS_MIN_KB = '64'
$env:VICTORY_CARD_REHASH_RUNS = '1'
$env:VICTORY_CARD_STEPS = '2'
$env:VICTORY_DISPLAY = 'fullscreen'
$env:VICTORY_EARLY_DEPTH = '1'
$env:VICTORY_FAULT_UNLOCKED = '1'
$env:VICTORY_FG_BARS_CLEAR = '1'
$env:VICTORY_FG_RECT = 'auto'
$env:VICTORY_FSR_FRAMEGEN = '1'
$env:VICTORY_GUARD_HOT = '50'
$env:VICTORY_HEAP_SYNC_AT_SUBMIT = '1'
$env:VICTORY_HEAP_SYNC_FIRST = '1'
$env:VICTORY_HELPER_PRIORITY = '1'
$env:VICTORY_INDIRECT_BATCH = '2'
$env:VICTORY_INDIRECT_WINDOW = '1'
$env:VICTORY_JOIN_COPIES = '1'
$env:VICTORY_JOIN_PARTS = '1'
$env:VICTORY_LAUNCHER_KEYS = '1'
$env:VICTORY_LEAVE_OUT = '02384a60fda6f2d0,731a39171b568298,5dc3b25986622949,6f225b641c5b0708'
$env:VICTORY_LEVELS_ON_DEMAND = '0'
$env:VICTORY_TEXTURE_FIRST_UPLOADS = '1'
$env:VICTORY_MAP_THREADS = '1'
$env:VICTORY_OFF_LINE = '1'
$env:VICTORY_PASSES_HOT = '1'
$env:VICTORY_PIPELINE_BOOK = '1'
$env:VICTORY_POOL_SMALL = '0'
$env:VICTORY_PRELUDE_UPLOADS = '1'
$env:VICTORY_QUEUE_HOST_TEXTURES = '0'
$env:VICTORY_RELAY = '2'
$env:VICTORY_RELAY_COPY = '1'
$env:VICTORY_RIPE_BLOCKS = '0'
$env:VICTORY_KEEP_SHOWN = '2'
$env:VICTORY_SHOW_AFTER = '1'
$env:VICTORY_SHOW_NEW_LATER = '1'
$env:VICTORY_SOFT_VIEWS = 'copies'
$env:VICTORY_SPANS_QUICK = '1'
$env:VICTORY_STORE_BESIDE = '1'
$env:VICTORY_SUBMIT_SPLIT = '1'
$env:VICTORY_SYNC_FINE = '1'
$env:VICTORY_SYNC_IN_PLACE = '1'
$env:VICTORY_TABLED_REREAD = '1'
$env:VICTORY_TEXSPK_PASS_MS = '8'
$env:VICTORY_TEXTURE_CATCHUP = '1'
$env:VICTORY_TEXTURE_NO_WAIT = '1'
$env:VICTORY_TEXTURE_POOL = '1'
$env:VICTORY_POOL_PACK = '1'
$env:VICTORY_TEXTURE_STAGE_MS = '16'
$env:VICTORY_THIN = '1'
$env:VICTORY_UPLOAD_AHEAD = '1'
$env:VICTORY_WC_NO_BACK = '0'
$env:VICTORY_WC_NO_BACK_MIN_KB = '1024'
$env:VICTORY_WIDE_BACK = '1'
$env:VICTORY_DLSS = '1'
$env:VICTORY_DLSS_MODE = 'performance'
$env:VICTORY_FRAMEGEN_FRAMES = '2'
$env:VICTORY_VRAM_BUDGET_MB = '7168'
$env:VICTORY_WATER_LIGHT = '0'
$env:VICTORY_GUARD_BATCH = '1'
$env:VICTORY_DSTORAGE_WORKERS = '12'
$env:VICTORY_LOG = 'warn,victory_gpu::pipeline::library=info,victory_gpu::pipeline::make=info,victory_gpu::frame_times=info,victory_gpu::streamline=info,victory_gpu::host=info,victory_hle::modules::dstorage=info'

Push-Location -LiteralPath (Split-Path -Parent $Game)
try {
    $archive = Join-Path $PWD 'shaders.rpf'
    if (!(Test-Path -LiteralPath $archive -PathType Leaf)) {
        throw 'A pasta do jogo precisa conter shaders.rpf.'
    }
    & $runner shaders --jobs 2 $archive
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    & $runner warm --used --jobs 2
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    if (!$PrepareOnly) {
        & $runner run --console series-s --execute $Game
        exit $LASTEXITCODE
    }
} finally {
    Pop-Location
}
