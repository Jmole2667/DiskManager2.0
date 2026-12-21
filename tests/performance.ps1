# A repeatable, equal-scope synthetic metadata fixture. Run on CI or an explicitly
# chosen Windows development environment; writes only newly created temp files.
param([ValidateRange(1000,1000000)][int]$Files=100000)
$ErrorActionPreference='Stop'
$root=Join-Path ([IO.Path]::GetTempPath()) ("diskforge-perf-"+[guid]::NewGuid())
if(Test-Path -LiteralPath $root){throw 'Fixture already exists'}
New-Item -Path $root -ItemType Directory | Out-Null
try {
    $data=[byte[]]::new(257)
    for($i=0;$i -lt $Files;$i++){
        if($i % 200 -eq 0){
            $dir=Join-Path $root ("d"+[int][Math]::Floor($i/200))
            New-Item -Path $dir -ItemType Directory | Out-Null
        }
        [IO.File]::WriteAllBytes((Join-Path $dir "f-$i.bin"),$data)
    }
    $rows=@()
    foreach($engine in @('walk','index','index','walk','walk','index')){
        $raw = & target/release/md-bench.exe $engine $root
        if($LASTEXITCODE -ne 0){throw "Benchmark failed: $engine"}
        $r=$raw|ConvertFrom-Csv
        if([long]$r.files -ne $Files -or [long]$r.logical_bytes -ne ($Files*257) -or [long]$r.errors -ne 0){throw "Unequal coverage: $engine"}
        $r | Add-Member -NotePropertyName engine -NotePropertyValue $engine
        $rows += $r
        Write-Host "$engine : $($raw -join '; ')"
    }
    $rows | Export-Csv -NoTypeInformation performance.csv
    foreach($group in $rows | Group-Object engine) {
        $times=@($group.Group | ForEach-Object {[double]$_.elapsed_ms} | Sort-Object)
        $median=$times[[int][Math]::Floor($times.Count/2)]
        Write-Host "$($group.Name): median $median ms; warm/cold cache not controlled."
    }
} finally {Remove-Item -LiteralPath $root -Force -Recurse}
