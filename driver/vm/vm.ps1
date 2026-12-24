<#
.SYNOPSIS
    Drives the test VM from the host with VMware's vmrun. Runs on the host.

.DESCRIPTION
    Lets the host (and an agent working on it) power the VM, move between
    snapshots, copy files in and out, and run PowerShell inside the guest with
    its output brought back, so the runbook's guest steps need no hands on the
    VM window.

    Not a kernel debugger: a live debugger bugchecks this VM (NMI 0x80, a known
    VMware issue). Crashes are still read from minidumps; `pull`
    fetches them for analyze-minidump.ps1.

    Needs VMware Tools in the guest. The VM is encrypted and guest commands need
    a guest login, so both passwords are kept in one file that only this Windows
    user can decrypt (Export-Clixml, DPAPI): run `.\vm.ps1 setup` yourself once.
    vmrun takes them on its command line, so they show in the host's process
    list while it runs; acceptable for a throwaway test VM only.

    Set PATTIE_VMX to the VM's .vmx file (or pass -Vmx). Set PATTIE_VMRUN to
    vmrun.exe if VMware isn't in its default folder (or pass -VmRun).

.EXAMPLE
    .\vm.ps1 setup                                  # once, interactive
    .\vm.ps1 status
    .\vm.ps1 revert debug-ready
    .\vm.ps1 start
    .\vm.ps1 push ..\..\target\vm-package C:\vm-package
    .\vm.ps1 run 'cd C:\vm-package; .\install-in-vm.ps1 -Verifier'
    .\vm.ps1 reboot
    .\vm.ps1 pull C:\Windows\Minidump D:\VMs\dumps
    .\vm.ps1 screenshot shot.png
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true, Position = 0)]
    [ValidateSet('setup', 'status', 'start', 'stop', 'reboot', 'pause', 'unpause', 'snapshots',
        'snapshot', 'revert', 'push', 'pull', 'run', 'screenshot', 'wait')]
    [string]$Command,
    [Parameter(Position = 1)][string]$Arg1,
    [Parameter(Position = 2)][string]$Arg2,
    [string]$Vmx = $env:PATTIE_VMX,
    [string]$VmRun = $env:PATTIE_VMRUN,
    # Seconds `run` waits for the guest command before giving up on it.
    [int]$TimeoutSec = 600,
    # Guest Windows account `setup` asks for (an administrator in the guest).
    [string]$GuestUser = 'admin',
    [switch]$Hard
)

$ErrorActionPreference = 'Stop'
$secrets = Join-Path $env:LOCALAPPDATA 'pattie-vm\credentials.xml'

if (-not $VmRun) { $VmRun = "${env:ProgramFiles(x86)}\VMware\VMware Workstation\vmrun.exe" }
if (-not (Test-Path $VmRun)) { throw "Missing vmrun.exe: $VmRun. Set PATTIE_VMRUN to it, or pass -VmRun." }
if (-not $Vmx) { throw 'No VM given. Set PATTIE_VMX to its .vmx file, or pass -Vmx.' }
if (-not (Test-Path $Vmx)) { throw "Missing VM: $Vmx" }

if ($Command -eq 'setup') {
    $vmPass = Get-Credential -UserName 'vm' -Message '1 of 2: the password VMware asks for when opening the encrypted VM (user name ignored)'
    $guest = Get-Credential -UserName $GuestUser -Message "2 of 2: the Windows sign-in password of '$GuestUser' INSIDE the VM"
    New-Item -ItemType Directory -Force (Split-Path $secrets) | Out-Null
    @{ Vm = $vmPass; Guest = $guest } | Export-Clixml -Path $secrets
    Write-Host "Saved to $secrets (readable only by this Windows user)."
    return
}

if (-not (Test-Path $secrets)) { throw "No credentials yet. Run '.\vm.ps1 setup' yourself first." }
$creds = Import-Clixml $secrets
$vp = $creds.Vm.GetNetworkCredential().Password
$gu = $creds.Guest.UserName
$gp = $creds.Guest.GetNetworkCredential().Password
# Windows refuses guest-operation logins with a blank password (LimitBlankPasswordUse),
# and Windows PowerShell drops an empty argument, which shifts vmrun's arguments.
if (-not $gp -and $Command -notin 'status', 'snapshots', 'snapshot', 'revert', 'stop') {
    throw "The saved guest account '$gu' has no password. Give it one in the VM, then run '.\vm.ps1 setup' again."
}

function Invoke-VmRun {
    param([string[]]$VmArgs, [switch]$Guest, [switch]$AllowFail)
    $all = @('-T', 'ws', '-vp', $vp)
    if ($Guest) { $all += @('-gu', $gu, '-gp', $gp) }
    $all += $VmArgs
    $out = & $VmRun @all 2>&1
    $code = $LASTEXITCODE
    if ($code -ne 0 -and -not $AllowFail) { throw "vmrun $($VmArgs[0]) failed ($code): $out" }
    $out
}

function Test-Running { (& $VmRun -T ws list) -contains $Vmx }

function Wait-Guest {
    param([int]$Seconds = 300)
    $deadline = (Get-Date).AddSeconds($Seconds)
    while ((Get-Date) -lt $deadline) {
        $state = Invoke-VmRun -VmArgs @('checkToolsState', $Vmx) -AllowFail
        if ("$state" -match 'running') {
            # Tools answer before the guest login works; probe with a real guest call.
            $probe = Invoke-VmRun -Guest -VmArgs @('directoryExistsInGuest', $Vmx, 'C:\Windows') -AllowFail
            if ("$probe" -match 'The directory exists') { return }
        }
        Start-Sleep -Seconds 5
    }
    throw "Guest not ready after $Seconds s (VMware Tools installed? login right?)"
}

switch ($Command) {
    'status' {
        "running:   $(Test-Running)"
        if (Test-Running) { "tools:     $(Invoke-VmRun -VmArgs @('checkToolsState', $Vmx) -AllowFail)" }
        Invoke-VmRun -VmArgs @('listSnapshots', $Vmx)
    }
    'start' {
        # nogui: no extra window; the VM still shows in Workstation if it's open.
        if (-not (Test-Running)) { Invoke-VmRun -VmArgs @('start', $Vmx, 'nogui') | Out-Null }
        Wait-Guest
        'guest ready'
    }
    'stop' { Invoke-VmRun -VmArgs @('stop', $Vmx, $(if ($Hard) { 'hard' } else { 'soft' })) | Out-Null }
    'reboot' {
        Invoke-VmRun -VmArgs @('reset', $Vmx, $(if ($Hard) { 'hard' } else { 'soft' })) | Out-Null
        Start-Sleep -Seconds 20
        Wait-Guest
        'guest ready'
    }
    # The guest stands still and is told nothing; on unpause its clock jumps ahead (section I, step 2).
    'pause' { Invoke-VmRun -VmArgs @('pause', $Vmx) | Out-Null; 'paused' }
    'unpause' { Invoke-VmRun -VmArgs @('unpause', $Vmx) | Out-Null; 'running again' }
    'wait' { Wait-Guest -Seconds $(if ($Arg1) { [int]$Arg1 } else { 300 }); 'guest ready' }
    'snapshots' { Invoke-VmRun -VmArgs @('listSnapshots', $Vmx) }
    'snapshot' {
        if (-not $Arg1) { throw 'snapshot <name>' }
        Invoke-VmRun -VmArgs @('snapshot', $Vmx, $Arg1) | Out-Null
        "took snapshot '$Arg1'"
    }
    'revert' {
        if (-not $Arg1) { throw 'revert <snapshot>' }
        Invoke-VmRun -VmArgs @('revertToSnapshot', $Vmx, $Arg1) | Out-Null
        "reverted to '$Arg1' (powered off unless the snapshot was taken running; use start)"
    }
    'push' {
        if (-not $Arg1 -or -not $Arg2) { throw 'push <host path> <guest path>' }
        $src = (Resolve-Path $Arg1).Path
        if (Test-Path $src -PathType Container) {
            Invoke-VmRun -Guest -VmArgs @('createDirectoryInGuest', $Vmx, $Arg2) -AllowFail | Out-Null
            foreach ($f in Get-ChildItem $src -Recurse -File) {
                $rel = $f.FullName.Substring($src.Length).TrimStart('\')
                $dst = Join-Path $Arg2 $rel
                $dir = Split-Path $dst
                Invoke-VmRun -Guest -VmArgs @('createDirectoryInGuest', $Vmx, $dir) -AllowFail | Out-Null
                Invoke-VmRun -Guest -VmArgs @('copyFileFromHostToGuest', $Vmx, $f.FullName, $dst) | Out-Null
                "  $rel"
            }
        } else {
            Invoke-VmRun -Guest -VmArgs @('copyFileFromHostToGuest', $Vmx, $src, $Arg2) | Out-Null
        }
        "pushed $src -> $Arg2"
    }
    'pull' {
        if (-not $Arg1 -or -not $Arg2) { throw 'pull <guest path> <host path>' }
        $isDir = "$(Invoke-VmRun -Guest -VmArgs @('directoryExistsInGuest', $Vmx, $Arg1) -AllowFail)" -match 'exists'
        if ($isDir) {
            New-Item -ItemType Directory -Force $Arg2 | Out-Null
            $names = Invoke-VmRun -Guest -VmArgs @('listDirectoryInGuest', $Vmx, $Arg1) |
                Where-Object { $_ -and $_ -notmatch '^Directory list:' }
            # Top-level files only (enough for C:\Windows\Minidump); subfolders are skipped.
            foreach ($n in $names) {
                $sub = Invoke-VmRun -Guest -VmArgs @('directoryExistsInGuest', $Vmx, (Join-Path $Arg1 $n)) -AllowFail
                if ("$sub" -match 'The directory exists') { "  (skipped folder $n)"; continue }
                Invoke-VmRun -Guest -VmArgs @('copyFileFromGuestToHost', $Vmx, (Join-Path $Arg1 $n), (Join-Path $Arg2 $n)) -AllowFail | Out-Null
                "  $n"
            }
        } else {
            Invoke-VmRun -Guest -VmArgs @('copyFileFromGuestToHost', $Vmx, $Arg1, $Arg2) | Out-Null
        }
        "pulled $Arg1 -> $Arg2"
    }
    'run' {
        if (-not $Arg1) { throw "run '<PowerShell command>'" }
        # vmrun gives back no output, so the guest writes it to a file we fetch.
        $id = [guid]::NewGuid().ToString('N').Substring(0, 8)
        $gScript = "C:\Windows\Temp\pattie-run-$id.ps1"
        $gOut = "C:\Windows\Temp\pattie-run-$id.txt"
        $local = Join-Path $env:TEMP "pattie-run-$id"
        $wrapped = @"
`$ErrorActionPreference = 'Continue'
`$code = 0
try {
    & { $Arg1 } *>&1 | Out-String -Width 200 | Set-Content -Path '$gOut' -Encoding utf8
    if (`$LASTEXITCODE) { `$code = `$LASTEXITCODE }
} catch {
    "`$_" | Add-Content -Path '$gOut' -Encoding utf8
    `$code = 1
}
exit `$code
"@
        Set-Content -Path "$local.ps1" -Value $wrapped -Encoding utf8
        try {
            Invoke-VmRun -Guest -VmArgs @('copyFileFromHostToGuest', $Vmx, "$local.ps1", $gScript) | Out-Null
            $job = Start-Job -ScriptBlock {
                param($VmRun, $a)
                & $VmRun @a 2>&1
                $LASTEXITCODE
            } -ArgumentList $VmRun, @('-T', 'ws', '-vp', $vp, '-gu', $gu, '-gp', $gp,
                'runProgramInGuest', $Vmx,
                'C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe',
                # Separate words: Windows PowerShell would quote one spaced string as a single argument.
                '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $gScript)
            if (-not (Wait-Job $job -Timeout $TimeoutSec)) {
                Stop-Job $job
                Write-Warning "Guest command still running after $TimeoutSec s; output so far:"
            }
            $result = Receive-Job $job
            Remove-Job $job -Force
            Invoke-VmRun -Guest -VmArgs @('copyFileFromGuestToHost', $Vmx, $gOut, "$local.txt") -AllowFail | Out-Null
            if (Test-Path "$local.txt") { Get-Content "$local.txt" }
            Invoke-VmRun -Guest -VmArgs @('deleteFileInGuest', $Vmx, $gScript) -AllowFail | Out-Null
            Invoke-VmRun -Guest -VmArgs @('deleteFileInGuest', $Vmx, $gOut) -AllowFail | Out-Null
            "[guest exit: $($result | Select-Object -Last 1)]"
        } finally {
            Remove-Item "$local.ps1", "$local.txt" -ErrorAction SilentlyContinue
        }
    }
    'screenshot' {
        if (-not $Arg1) { throw 'screenshot <host .png>' }
        Invoke-VmRun -Guest -VmArgs @('captureScreen', $Vmx, [IO.Path]::GetFullPath((Join-Path (Get-Location) $Arg1))) | Out-Null
        "saved $Arg1"
    }
}
