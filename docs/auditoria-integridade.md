# Auditoria de integridade e recuperação

Comparação estática das cópias locais do [Rose ee367e5](https://github.com/Alban1911/Rose/tree/ee367e5c981fa3dc8b983315f59b095ca91cbf8f), do [Magnolia 1.2.5 6a57e18](https://github.com/Alban1911/Magnolia/tree/6a57e1866424ca03745fccc3e248d15703ea54a6) e do SkinLabs em 5fc00d9 com as alterações locais. O ZIP identifica SkinLabs 0.3.11. Não foi demonstrada equivalência entre o executável do incidente e a árvore atual.

## 1. Integridade e procedência

Magnolia e SkinLabs conferem SHA-256 dos trechos antes e depois da recuperação. Compare [Magnolia, linhas 182–187](https://github.com/Alban1911/Magnolia/blob/6a57e1866424ca03745fccc3e248d15703ea54a6/src/apply/state/restore.rs#L182-L187) com [SkinLabs, linhas 185–196](../src/apply/state/restore.rs#L185). Para arquivos substituídos por inteiro, o SkinLabs também relê o destino e compara seu hash com o registro original em [restore.rs, linha 224](../src/apply/state/restore.rs#L224). No Magnolia, a rotina correspondente confere a cópia temporária. Não confirmei cobertura equivalente por hash no Rose.

Um backup pode reproduzir fielmente um arquivo que já estava alterado. A [referência local do SkinLabs](../src/ui/reference.rs#L12) vem de um reparo anterior, cobre Global, UI e Audio e exige manifesto e versão compatíveis. A checagem dos três não certifica Map11, Map12 ou os dois arquivos da Briar. Os valores não são assinaturas publicadas pela Riot.

## 2. Backups e perda de evidência

O [teste de atualização do Rose](https://github.com/Alban1911/Rose/blob/ee367e5c981fa3dc8b983315f59b095ca91cbf8f/test/test_installer_safety.py#L97) exige que o instalador preserve diretórios de recuperação não vazios. É um teste do instalador, sem garantia sobre o conteúdo dos WADs.

O [SkinLabs](../src/apply/state/restore.rs#L399) distingue falha de gravação de conteúdo alterado por outro processo. Em `Outcome::Failed`, mantém o registro para nova tentativa. Em `Outcome::Changed`, evita sobrescrever o arquivo, emite aviso e encaminha o backup para descarte. A mensagem presume possível atualização ou reparo sem comprovar a origem. [remove.rs](../src/apply/state/remove.rs#L82) faz a limpeza. A [pausa por aviso](../src/ui/jobs.rs#L265) é reversível e não equivale a uma validação independente.

**P0** Preservar em quarentena o registro e a cópia de origem quando a divergência não tiver explicação confirmada. Não restaurar bytes de outra versão. Mostrar o arquivo como pendente até validação. Testar alteração externa seguida de reinício, com preservação de evidência e sem sobrescrita.

## 3. Atualizações e reparos

O [Magnolia](https://github.com/Alban1911/Magnolia/blob/6a57e1866424ca03745fccc3e248d15703ea54a6/src/ui/repair.rs#L125) pode agendar sincronização com `sync_pending`. O [observador local](../src/ui/repair.rs#L1) ficou somente para leitura. Manter esse comportamento. A preservação de dados durante atualização do Rose não demonstra compatibilidade com um patch novo do jogo.

**P1** Ampliar a referência para todos os arquivos afetados, separando versão, plataforma e idioma. Recusar a criação automática de referência a partir de arquivos suspeitos. Testar troca de manifesto durante a leitura, referência ausente e mudança de idioma.

## 4. Encerramento e falhas

O [Rose](https://github.com/Alban1911/Rose/blob/ee367e5c981fa3dc8b983315f59b095ca91cbf8f/main/__init__.py#L262-L269) chama `recover_at_startup()` e registra exceções sem interromper a inicialização nessa função. Isso não demonstra que o restante do app permita continuar após uma falha. O [Magnolia](https://github.com/Alban1911/Magnolia/blob/6a57e1866424ca03745fccc3e248d15703ea54a6/src/ui/settings.rs#L54) usa `stop_on_close` habilitado por padrão, configurável. O [SkinLabs](../src/ui/close.rs#L71) trata estado ilegível como pendência, tenta pausar e agenda recuperação. [last_match.rs](../src/ui/last_match.rs#L17) depende de estado e log disponíveis para classificar uma interrupção.

**P0** Separar ausência de diagnóstico de encerramento normal. Se havia uma partida confirmada com alterações e o log sumiu ou falhou na leitura, restaurar, manter pausa e registrar resultado inconclusivo. Testar também cancelamento de seleção sem partida para evitar classificar cancelamento como falha.

## 5. Dependências e permissões

O Rose usa Python 3.11 ou posterior e versões fixadas em requirements.txt. [Rose.spec](https://github.com/Alban1911/Rose/blob/ee367e5c981fa3dc8b983315f59b095ca91cbf8f/Rose.spec#L410) solicita administração e installer.iss, linha 34, também. O build.rs do Magnolia configura recursos do Windows sem exigir elevação nesse arquivo. O [SkinLabs](../build.rs#L9) exige administração na distribuição. [Cargo.toml](../Cargo.toml#L18) acrescenta base64, getrandom, url e recursos do Windows em relação ao Magnolia. Não houve varredura de vulnerabilidades nem inspeção de binários distribuídos.

**P1** Testar biblioteca, relatórios e comparação de hashes como usuário comum. Restringir privilégios às operações que realmente os exigem. Validar que acesso negado preserve estado e backups. Verificar dependências de distribuição e licenças antes de publicar.

## 6. Interfaces e conformidade

O Rose contém lcu/core/lcu_api.py e integração Pengu. Magnolia e SkinLabs incluem servidor local (Magnolia, src/ui/mod.rs, linha 92). O SkinLabs adiciona plugin/index.js, ausente na árvore do Magnolia 1.2.5 revisada. Corrijo aqui a classificação anterior de que ambos incluíam esse plugin. A presença desses componentes não comprova autorização. A [documentação da Riot](https://developer.riotgames.com/docs/lol#league-client-api) classifica a API do cliente como sem suporte oficial. Separar no inventário cada integração, finalidade, dados lidos e autorização. Não assumir que acesso ao cliente autoriza alteração de arquivos.

**P2** Exibir no relatório da sessão quantos arquivos foram alterados, restaurados a partir de backup, comparados com referência independente, ignorados ou ficaram pendentes. Preservar as categorias separadamente.

## Validação e limites

Executado no SkinLabs com dados de teste

```powershell
cargo test --locked --lib --quiet -- apply::state::tests::restore ui::tests::failed_match_end ui::tests::crash_reports ui::reference
```

20 passaram, 452 ficaram fora do filtro. Rose e Magnolia foram revisados estaticamente. Nenhuma partida foi iniciada. O incidente das 21h37 mostra seis nomes no alerta e sete no histórico. A diferença é Map12. O conjunto não permite determinar qual alteração causou o aviso nem comparar taxas de detecção.
