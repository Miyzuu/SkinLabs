# Dependências e licenças de distribuição do SkinLabs

Auditoria do checkout `5fc00d9` (SkinLabs 0.3.11), com Magnolia 1.2.5 e o grafo Cargo de `x86_64-pc-windows-msvc`. Na revisão auditada, o workflow de release publica `SkinLabs.exe` e `SkinLabs-Instalador.exe` a partir do mesmo executável. O GitHub Pages publica `site/`. As duas entregas precisam levar os avisos correspondentes aos arquivos que distribuem. [Release no checkout auditado](https://github.com/Miyzuu/SkinLabs/blob/5fc00d9/.github/workflows/release.yml), [workflow do site](../.github/workflows/pages.yml).

## Executáveis para Windows

| Componente | Evidência | Pendência para distribuição |
| --- | --- | --- |
| SkinLabs e Magnolia | O [MIT do repositório](../LICENSE) identifica os contribuidores do Magnolia. A release auditada anexava os dois EXEs. | Incluir o aviso MIT principal e os avisos de terceiros junto aos EXEs e na instalação. Verificar acesso aos avisos também para quem usa só o EXE portátil. |
| Crates Rust | [Inventário Windows](licencas-windows.csv) com 146 dependências de crates.io e o pacote local `magnolia`. Todos declaram licença. O CSV preserva as expressões originais, inclusive `AND`, `OR` e o histórico `MIT/Apache-2.0`. | Usar os textos e copyrights das versões travadas. O grafo inclui ferramentas de compilação e macros. Conferir a presença dos componentes na entrega antes de fechar os avisos. |
| Componentes nativos de crates | `ring 0.17.14` traz `LICENSE`, `LICENSE-BoringSSL` e `LICENSE-other-bits`. `zstd-sys 2.2.0+zstd.1.6.0` distribui código nativo e declara `BSD-3-Clause AND BSD-2-Clause`. `webpki-roots` declara `CDLA-Permissive-2.0`. | Conferir os textos e avisos nas subpastas e nos arquivos distribuídos. Para `AND`, considerar todas as licenças indicadas. |
| Loader WebView2 | `webview2-com-sys 0.33.0` declara MIT e usa `WebView2LoaderStatic.lib` no Windows MSVC. Os hashes da biblioteca estática e da DLL x64 no crate coincidiram com os arquivos do NuGet `Microsoft.Web.WebView2 1.0.2592.51`. O aplicativo requer o WebView2 Runtime na máquina. | Incluir o aviso de redistribuição binária da Microsoft para o loader e confirmar a composição do EXE final. Os três crates `webview2-com*` não trouxeram arquivo de aviso na própria raiz, de modo que o aviso MIT dos bindings também precisa ser conferido no [repositório de origem](https://github.com/wravery/webview2-rs/tree/d3999204be85efe4c73c0406668b863b25b3946d). [Licença do SDK verificado](https://www.nuget.org/packages/Microsoft.Web.WebView2/1.0.2592.51/License), [documentação do Runtime](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/distribution). |
| Pengu Loader v1.1.6 | O [código de integração](../src/ui/pengu.rs) embute `core.dll` e o [MIT do Pengu](../assets/pengu/LICENSE). Ambos são gravados na pasta `pengu` ao preparar o loader. A DLL coincide com a entrada `core.dll` do ZIP oficial. O MIT local coincide em conteúdo com o do tag. | Acompanhar o EXE com o aviso do Pengu desde a distribuição. Conferir avisos dos componentes do núcleo a partir do tag. O projeto do upstream referencia `libcef.lib`, mas o SkinLabs distribui a DLL do Pengu, sem copiar o restante do ZIP ou um runtime CEF. [Release oficial](https://github.com/PenguLoader/PenguLoader/releases/tag/v1.1.6), [projeto do núcleo no tag](https://github.com/PenguLoader/PenguLoader/blob/v1.1.6/core/core.vcxproj). |
| Interface, ícones, plugin e catálogo | `build.rs` inclui `assets/mylabs.ico`. O código embute `assets/mylabs-64.png`, HTML/CSS/JS, `plugin/index.js`, `catalog.json.zst` e `src/catalog/seeds.json`. O catálogo descompactado contém 19 registros WAD com metadados. Os arquivos do jogo em si não constam da entrega auditada. | Registrar procedência dos ícones MyLabs e do material derivado de dados da Riot. O catálogo e as sementes merecem revisão de origem e termos de uso. [Política de projetos de fãs da Riot](https://www.riotgames.com/en/legal). |

O SHA-256 de `assets/pengu/core.dll` e da entrada correspondente no ZIP é `D56FCF8F182DD5D392214EB989869C53E6CB7E0BC2A2D111EA0A3B9D3C0A506F`. O SHA-256 da `WebView2LoaderStatic.lib` x64 do crate e do NuGet é `CF731A2320C94D988436D8DED5E0C42AB100BF75147AADCC419BCE2B3FCCA5C0`.

## Site e fontes

- `site/fonts/montserrat.woff2` declara Montserrat 9.000 e `site/fonts/raleway.woff2` declara Raleway 4.026. As duas fontes trazem copyright e URL da OFL na tabela de nomes, sem texto completo da licença. O diretório publicado também não traz os avisos OFL. Incluir os textos e copyrights correspondentes aos WOFF2, preservando o nome reservado de Raleway e documentando a origem de cada arquivo. O copyright interno do Montserrat menciona 2011, enquanto o `OFL.txt` do tag 9.000 menciona 2024. Registrar os dois avisos e a origem do WOFF2 ao fechar a pendência. [OFL do Montserrat 9.000](https://github.com/JulietaUla/Montserrat/blob/v9.000/OFL.txt), [OFL do Raleway](https://github.com/google/fonts/blob/main/ofl/raleway/OFL.txt), [FAQ oficial da OFL](https://openfontlicense.org/ofl-faq/).
- A interface do EXE referencia Montserrat e Raleway no Google Fonts por HTTPS. A entrega local dos WOFF2 vem do site. [HTML do aplicativo](../src/ui/page/index.html), [CSS do site](../site/style.css).
- `site/assets/lancamento.mp4`, `lancamento.jpg`, `app-escuro.webp` e `site/favicon.ico` são publicados com o site. O ícone tem o mesmo SHA-256 de `assets/mylabs.ico`. O rodapé credita Magnolia e Pengu, identifica o projeto de fãs e descreve a trilha como original. O MP4 tem faixa AAC de áudio e não traz campos de autoria ou copyright. Registrar junto ao projeto a procedência e as permissões do vídeo, da trilha, da capa e da captura. [Rodapé atual no checkout](../site/index.html).

## Reprodução

Use PowerShell 7 no Windows. O script lê o cache do Cargo e o lockfile sem rede. Em uma máquina sem os crates em cache, rode antes `cargo fetch --locked --target x86_64-pc-windows-msvc`.

```powershell
./docs/inventariar-licencas.ps1 |
    Export-Csv -LiteralPath docs/licencas-windows.csv -Encoding utf8

git ls-files -- LICENSE assets catalog.json.zst src/catalog/seeds.json plugin/index.js site |
    ForEach-Object { '{0}  {1}' -f (Get-FileHash -LiteralPath $_).Hash, $_ }
```

O script cruza os IDs de `resolve.nodes` com `packages` para respeitar o filtro de plataforma do Cargo. `AvisosNaRaizDoPacote` lista nomes de arquivo para revisão. O inventário não inspeciona o conteúdo desses arquivos nem os avisos em subpastas, e a presença no grafo não prova vínculo com o executável final. Para o Pengu, compare a entrada `core.dll` do ZIP oficial com a DLL versionada. Para o WebView2, compare `build/native/x64/WebView2LoaderStatic.lib` do NuGet com a biblioteca x64 do crate. [Cargo Book](https://doc.rust-lang.org/stable/cargo/commands/cargo-metadata.html).
