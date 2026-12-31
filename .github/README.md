# SkinLabs

[![CI](https://github.com/Miyzuu/SkinLabs/actions/workflows/ci.yml/badge.svg)](https://github.com/Miyzuu/SkinLabs/actions/workflows/ci.yml) · [Site](https://miyzuu.github.io/SkinLabs/) · [Baixar](https://github.com/Miyzuu/SkinLabs/releases/latest/download/SkinLabs-Instalador.exe)

App em Rust para Windows que põe skins customizadas da comunidade (`.fantome`, `.modpkg`) na seleção de campeões do League of Legends, como se fossem mais uma skin do campeão. Skins pagas da Riot ficam fora do escopo.

> [!WARNING]
> Projeto de fã, sem vínculo com a Riot Games. Os termos da Riot não permitem mods não autorizados. O uso pode levar à suspensão ou ao banimento da conta e é por conta e risco de quem joga.

## O que faz
- **Biblioteca:** adicionar skins, habilitar, consertar, buscar capa e versão nova, com foto do campeão e tag do tipo.
- **Seleção de campeões:** cada skin habilitada aparece no carrossel. As que só mudam a cor (tipo **Croma**) entram na roleta de cromas da skin a que pertencem. A roleta é criada quando a skin não tem uma.
- **Skins oficiais que você não tem** somem do carrossel (dá para desligar nas configurações).
- **Backup** opcional no Google Drive, depois de configurar as credenciais.

## Instalar
1. Baixe o [SkinLabs-Instalador.exe](https://github.com/Miyzuu/SkinLabs/releases/latest/download/SkinLabs-Instalador.exe). Windows 10 ou 11. Para usar sem instalar, baixe o `SkinLabs.exe` na [página da versão](https://github.com/Miyzuu/SkinLabs/releases/latest).
2. Abra e instale. O Windows pede permissão de administrador, e pode avisar que o editor é desconhecido: o app ainda não tem assinatura digital.
3. Aceite o termo e adicione as skins. Em **Plugins**, ligue **Carregar plugins no LoL** e reinicie o cliente.
4. Trave o campeão e escolha a skin no carrossel. Perto do fim da contagem a troca trava.

O X esconde o app na bandeja; **Sair** devolve os arquivos originais do jogo. Uma custom só aparece sobre as skins oficiais para as quais foi feita; o app escolhe a certa. Quando sai versão nova, o app avisa, baixa, confere e reabre atualizado.

Para remover, use os aplicativos instalados do Windows: ele devolve os arquivos do jogo e desliga os plugins antes. Se você usa o `SkinLabs.exe` sem instalar, desligue **Carregar plugins no LoL** e saia por **Sair** antes de apagar o arquivo. Sem isso, o cliente do LoL pode não abrir.

## Compilar
Rust 1.88 ou mais novo e as ferramentas C++ do Visual Studio.

```powershell
cargo build --release      # target\release\magnolia.exe
cargo test
node --test plugin/test.mjs
```

O SkinLabs abre com as permissões do usuário. O Windows pode pedir autorização ao instalar, atualizar ou remover uma instalação do sistema e ao ligar ou desligar os plugins. Se o acesso aos arquivos do jogo for negado, confira as permissões da pasta antes de tentar novamente.

Para publicar: mude `VERSION` em `src/ui/client.rs` e envie a tag `vX.Y.Z`. O GitHub testa, compila e publica o `SkinLabs.exe`.

## Créditos
O motor é o [Magnolia](https://github.com/Alban1911/Magnolia) (MIT), cujo README está na raiz. O jeito de escolher skins no cliente se inspira no [Rose](https://github.com/Alban1911/Rose) (MIT). O carregador de plugins é o do [Pengu Loader](https://github.com/PenguLoader/PenguLoader) (MIT), incluído em `assets/pengu`.
