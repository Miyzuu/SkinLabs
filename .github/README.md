# SkinLabs

App em Rust para Windows que põe skins customizadas da comunidade (`.fantome`, `.modpkg`) na seleção de campeões do League of Legends, como se fossem mais uma skin do campeão. Skins pagas da Riot ficam fora do escopo.

> [!WARNING]
> Projeto de fã, sem vínculo com a Riot Games. Os termos da Riot não permitem mods não autorizados. O uso pode levar à suspensão ou ao banimento da conta e é por conta e risco de quem joga.

## O que faz
- **Biblioteca:** adicionar skins, habilitar, consertar, buscar capa e versão nova, com foto do campeão e tag do tipo.
- **Seleção de campeões:** cada skin habilitada aparece no carrossel. As que só mudam a cor (tipo **Croma**) entram na roleta de cromas da skin a que pertencem. A roleta é criada quando a skin não tem uma.
- **Skins oficiais que você não tem** somem do carrossel (dá para desligar nas configurações).
- **Backup** opcional no Google Drive, depois de configurar as credenciais.

## Usar
1. Ter o League of Legends e o [Pengu Loader](https://pengu.lol) ativo.
2. Abrir o SkinLabs, aceitar o termo e adicionar as skins. O X esconde o app na bandeja; **Sair** devolve os arquivos originais do jogo.
3. Travar o campeão e escolher a skin no carrossel. Perto do fim da contagem a troca trava.

Uma custom só aparece sobre as skins oficiais para as quais foi feita; o app escolhe a certa.

## Compilar
Rust 1.88 ou mais novo e as ferramentas C++ do Visual Studio.

```powershell
cargo build --release      # target\release\magnolia.exe
cargo test
node --test plugin/test.mjs
```

## Créditos
O motor é o [Magnolia](https://github.com/Alban1911/Magnolia) (MIT), cujo README está na raiz. O jeito de escolher skins no cliente se inspira no [Rose](https://github.com/Alban1911/Rose) (MIT). O plugin roda no [Pengu Loader](https://github.com/PenguLoader/PenguLoader) (MIT).
