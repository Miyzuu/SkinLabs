$ErrorActionPreference = 'Stop'
$manifest = Join-Path $PSScriptRoot '../Cargo.toml'

$json = cargo metadata --manifest-path $manifest --locked --offline --format-version 1 --filter-platform x86_64-pc-windows-msvc
if ($LASTEXITCODE -ne 0) {
    throw "cargo metadata falhou (codigo $LASTEXITCODE)."
}
$metadata = $json | ConvertFrom-Json

$resolved = @{}
foreach ($node in $metadata.resolve.nodes) {
    $resolved[$node.id] = $true
}
if (-not $metadata.resolve.root -or -not $resolved.ContainsKey($metadata.resolve.root)) {
    throw 'Grafo resolvido sem o pacote raiz do SkinLabs.'
}

$packages = $metadata.packages | Where-Object { $resolved.ContainsKey($_.id) } | Sort-Object name, version, source
if (@($packages).Count -ne $resolved.Count) {
    throw 'O grafo resolvido tem pacotes sem metadados.'
}

foreach ($package in $packages) {
    $directory = Split-Path -LiteralPath $package.manifest_path
    $notices = Get-ChildItem -LiteralPath $directory -File |
        Where-Object Name -Match '^(LICENSE|LICENCE|COPYING|NOTICE|COPYRIGHT|PATENTS|UNLICENSE)([._-]|$)' |
        Sort-Object Name

    [pscustomobject]@{
        Crate = $package.name
        Versao = $package.version
        Origem = $package.source
        Licenca = $package.license
        ArquivoDeclarado = $package.license_file
        AvisosNaRaizDoPacote = $notices.Name -join ', '
    }
}
