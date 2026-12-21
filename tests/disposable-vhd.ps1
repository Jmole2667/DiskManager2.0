# CI ONLY. Never accepts a disk number, path or mount from a caller.
# All write operations are restricted to an independently verified, newly
# created, file-backed virtual disk under the runner temporary directory.
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or -not $env:RUNNER_TEMP) { throw 'CI-only fixture' }
$path = Join-Path $env:RUNNER_TEMP ("diskforge-test-" + [guid]::NewGuid().ToString() + ".vhd")
$script = "$path.diskpart.txt"
if (Test-Path -LiteralPath $path) { throw 'Fixture already exists' }
try {
    ('create vdisk file="' + $path + '" maximum=512 type=expandable') | Set-Content -LiteralPath $script -Encoding ascii
    & "$env:SystemRoot\System32\diskpart.exe" /s $script
    if ($LASTEXITCODE -ne 0 -or -not (Test-Path -LiteralPath $path)) { throw 'Could not create disposable VHD' }
    Mount-DiskImage -ImagePath $path -ErrorAction Stop | Out-Null
    function Get-FixtureDisk {
        $image = Get-DiskImage -ImagePath $path
        if (-not $image.Attached -or $image.ImagePath -ne $path) { throw 'VHD association not verified' }
        $items = @($image | Get-Disk)
        if ($items.Count -ne 1) { throw 'Ambiguous VHD association' }
        $d = $items[0]
        if ($d.IsBoot -or $d.IsSystem -or $d.IsOffline -or $d.IsReadOnly -or
            $d.BusType -ne 'File Backed Virtual' -or $d.Size -ne 536870912 -or
            [string]::IsNullOrWhiteSpace($d.UniqueId)) { throw 'Unsafe VHD fixture target' }
        return $d
    }
    $d = Get-FixtureDisk
    if ($d.PartitionStyle -ne 'RAW' -or $d.NumberOfPartitions -ne 0) { throw 'Fixture not blank' }
    $identity = $d.UniqueId
    Initialize-Disk -InputObject $d -PartitionStyle GPT -ErrorAction Stop
    $d = Get-FixtureDisk
    # A RAW -> GPT initialization may assign a new disk ID; use the new unique
    # ID for every subsequent operation, but always verify the image association.
    $identity = $d.UniqueId
    $p = New-Partition -InputObject $d -Size 320MB -AssignDriveLetter -ErrorAction Stop
    $d = Get-FixtureDisk
    if ($d.UniqueId -ne $identity -or $p.DiskNumber -ne $d.Number) { throw 'Fixture identity changed' }
    $p = Get-Partition -DiskNumber $d.Number -PartitionNumber $p.PartitionNumber
    if ($p.IsBoot -or $p.IsSystem -or -not $p.DriveLetter -or [string]::IsNullOrWhiteSpace($p.Guid)) { throw 'Unexpected fixture partition' }
    Format-Volume -Partition $p -FileSystem NTFS -NewFileSystemLabel 'DiskForgeFixture' -Confirm:$false -Force -ErrorAction Stop | Out-Null
    $root = "$($p.DriveLetter):\"
    $file = Join-Path $root 'test.bin'
    [IO.File]::WriteAllBytes($file, [byte[]]::new(65536))
    & target/release/md-bench.exe index $root
    if ($LASTEXITCODE -ne 0) { throw 'Index fixture failed' }
    & target/release/md-bench.exe allocation "$($p.DriveLetter):"
    if ($LASTEXITCODE -ne 0) { throw 'Allocation fixture failed' }
    & target/release/md-bench.exe plan $d.Number $p.PartitionNumber
    if ($LASTEXITCODE -ne 0) { throw 'Partition preview fixture failed' }
    # Probe direct NTFS diagnostic. Unsupported MFT layout is reported, not
    # silently treated as a normal filesystem scan.
    & target/release/md-bench.exe mft "$($p.DriveLetter):"
    if ($LASTEXITCODE -ne 0) { Write-Warning 'Experimental MFT diagnostic declined fixture' }
    # Exercise provider only, never invoke unvalidated app write functionality.
    $d = Get-FixtureDisk
    if ($d.UniqueId -ne $identity) { throw 'Fixture identity changed' }
    $current = Get-Partition -DiskNumber $d.Number -PartitionNumber $p.PartitionNumber
    if ($current.Guid -ne $p.Guid -or $current.Offset -ne $p.Offset -or $current.Size -ne $p.Size) { throw 'Fixture partition changed' }
    $limits = Get-PartitionSupportedSize -InputObject $current
    if ($limits.SizeMax -le $current.Size) { throw 'Test extension is unsupported' }
    $newSize = 384MB
    if ($newSize -gt $limits.SizeMax) { throw 'Unexpected fixture capacity' }
    & target/release/df-admin.exe --ci-vhd $path $d.Number $current.PartitionNumber resize $newSize
    if ($LASTEXITCODE -ne 0) { throw "Helper extend failed" }
    $current = Get-Partition -DiskNumber $d.Number -PartitionNumber $p.PartitionNumber
    if ($current.Size -ne $newSize -or (Get-Item -LiteralPath $file).Length -ne 65536) { throw 'Extension verification failed' }
    $limits = Get-PartitionSupportedSize -InputObject $current
    if ($p.Size -lt $limits.SizeMin) { throw 'Fixture shrink unsupported' }
    $d = Get-FixtureDisk
    if ($d.UniqueId -ne $identity -or $current.DiskNumber -ne $d.Number) { throw 'Fixture identity changed' }
    & target/release/df-admin.exe --ci-vhd $path $d.Number $current.PartitionNumber resize $p.Size
    if ($LASTEXITCODE -ne 0) { throw "Helper shrink failed" }
    $current = Get-Partition -DiskNumber $d.Number -PartitionNumber $p.PartitionNumber
    if ($current.Size -ne $p.Size -or (Get-Item -LiteralPath $file).Length -ne 65536) { throw 'Shrink verification failed' }
    & target/release/df-admin.exe --ci-vhd $path $d.Number $current.PartitionNumber label "DFRename"
    if ($LASTEXITCODE -ne 0 -or (Get-Volume -Partition $current).FileSystemLabel -ne 'DFRename') { throw 'Helper label failed' }
    $letter = @('Z','Y','X','W','V','U' | Where-Object { -not (Get-PSDrive -Name $_ -ErrorAction SilentlyContinue) -and -not (Get-Volume -DriveLetter $_ -ErrorAction SilentlyContinue) })[0]
    if (-not $letter) { throw 'No free fixture letter' }
    & target/release/df-admin.exe --ci-vhd $path $d.Number $current.PartitionNumber letter $letter
    if ($LASTEXITCODE -ne 0) { throw 'Helper letter failed' }
    $after=Get-Partition -DiskNumber $d.Number -PartitionNumber $current.PartitionNumber
    if ($after.Guid -ne $p.Guid -or $after.DriveLetter -ne $letter -or (Get-Item -LiteralPath "$($letter):\test.bin").Length -ne 65536) { throw 'Letter verification failed' }
    $r=@{target=@{diskNumber=[uint32]$d.Number;partitionNumber=[uint32]$after.PartitionNumber;model=[string]$d.FriendlyName;diskId=[string]$d.UniqueId;partitionId=[string]$after.Guid;offset=([uint64]$after.Offset+1);size=[uint64]$after.Size;diskSize=[uint64]$d.Size;minimum=$null;maximum=$null;blocked=$false;reason=""};operation=@{kind="label";value="MUST_NOT_CHANGE"}}
    $json=$r|ConvertTo-Json -Compress -Depth 4
    $hex=[Convert]::ToHexString([Text.Encoding]::UTF8.GetBytes($json))
    & target/release/df-admin.exe --ci-request $path $hex
    if ($LASTEXITCODE -eq 0 -or (Get-Volume -Partition $after).FileSystemLabel -ne 'DFRename') { throw 'Stale partition request was not rejected' }
    function Invoke-FixtureRequest($partition,$operation){
        $disk=Get-FixtureDisk
        if($disk.UniqueId -ne $identity -or $partition.DiskNumber -ne $disk.Number){throw 'Fixture identity changed'}
        $target=@{diskNumber=[uint32]$disk.Number;partitionNumber=[uint32]$partition.PartitionNumber;model=[string]$disk.FriendlyName;diskId=[string]$disk.UniqueId;partitionId=[string]$partition.Guid;offset=[uint64]$partition.Offset;size=[uint64]$partition.Size;diskSize=[uint64]$disk.Size;minimum=$null;maximum=$null;blocked=$false;reason=""}
        $json=@{target=$target;operation=$operation}|ConvertTo-Json -Compress -Depth 6
        $hex=[Convert]::ToHexString([Text.Encoding]::UTF8.GetBytes($json))
        & target/release/df-admin.exe --ci-request $path $hex
        if($LASTEXITCODE -ne 0){throw "Helper request failed: $($operation.kind)"}
    }
    $oldFile="$($letter):\test.bin"
    $oldHash=(Get-FileHash -LiteralPath $oldFile -Algorithm SHA256).Hash
    Invoke-FixtureRequest $after @{kind='create';value=@{size=[uint64](64MB);label='DFScratch'}}
    $new=@(Get-Partition -DiskNumber $d.Number | Where-Object { $_.Offset -ge ($after.Offset+$after.Size) -and $_.Size -eq 64MB })
    if($new.Count -ne 1 -or $new[0].Guid -eq $after.Guid -or (Get-Volume -Partition $new[0]).FileSystemLabel -ne 'DFScratch'){throw 'Create fixture verification failed'}
    $new=$new[0]
    $scratch="$($new.DriveLetter):\scratch.bin"
    [IO.File]::WriteAllBytes($scratch,[byte[]]::new(4096))
    Invoke-FixtureRequest $new @{kind='format';value=@{label='DFFormatted';confirmation=("FORMAT DISK "+$d.Number+" PARTITION "+$new.PartitionNumber)}}
    if((Test-Path -LiteralPath $scratch) -or (Get-Volume -Partition $new).FileSystemLabel -ne 'DFFormatted'){throw 'Format fixture verification failed'}
    Invoke-FixtureRequest $new @{kind='delete';value=@{confirmation=("DELETE DISK "+$d.Number+" PARTITION "+$new.PartitionNumber)}}
    if(@(Get-Partition -DiskNumber $d.Number | Where-Object Guid -eq $new.Guid).Count -ne 0){throw 'Delete fixture verification failed'}
    if((Get-FileHash -LiteralPath $oldFile -Algorithm SHA256).Hash -ne $oldHash){throw 'Original fixture file changed'}
    Write-Host 'VHD fixture: all six helper operations verified; stale request rejected; original fixture file preserved.'   
} finally {
    if (Test-Path -LiteralPath $path) {
        try { Dismount-DiskImage -ImagePath $path -ErrorAction Stop | Out-Null } catch { Write-Warning $_ }
        Remove-Item -LiteralPath $path -ErrorAction SilentlyContinue
    }
    Remove-Item -LiteralPath $script -ErrorAction SilentlyContinue
}

# All assertions passed, including expected stale-request denial.
exit 0
