# SkinLabs — entrega das correções de integridade

O trabalho foi separado em dez conversas técnicas e uma de integração. A revisão foi feita na árvore local, sobre a base 5fc00d9 com alterações anteriores preservadas. O diagnóstico que motivou o trabalho está na [auditoria original](auditoria-integridade.md).

## Responsáveis e resultados

| Prioridade | Conversa | Modelo | Resultado e código |
|---|---|---|---|
| P0 | preservar | GPT-6.3 Astra | [Restauração](../src/apply/state/restore.rs#L346) retém backups quando não consegue reconhecer o conteúdo atual. Registros anteriores sobrepostos aguardam a resolução do mais recente. |
| P0 | quarentena | GPT-6.3 Astra | [Manifesto de quarentena](../src/apply/state/quarantine.rs#L25) persistente. Preserva as cópias nos locais originais e acompanha tentativas parciais. |
| P0 | log | GPT-6.2 Sol | [Diagnóstico](../src/ui/last_match.rs#L22) distingue partida observada de seleção cancelada. Partida confirmada com log ausente ou ilegível deixa os mods pausados. |
| P0 | bloqueio | GPT-6.3 Astra | [Controle de retomada](../src/ui/integrity.rs#L16) impede uso com quarentena. A fila confere novamente a pausa antes das operações. A recuperação permanece disponível. |
| P1 | referencias | GPT-6.3 Astra | [Comparação](../src/ui/reference.rs#L83) considera os sete WADs do incidente e os nomes do histórico local. O inventário da pasta do jogo limita os arquivos elegíveis para leitura. |
| P1 | identidade | GPT-6.2 Sol | [Identificação da versão](../src/ui/reference/identity.rs#L23) confere versão, plataforma, idioma e SHA-256 do manifesto. Detecta substituição dos arquivos de identificação durante a comparação. |
| P1 | privilegios | GPT-6.3 Astra | [Manifesto](../build.rs) usa asInvoker. [Manutenção do sistema](../src/setup.rs#L119) solicita elevação separadamente. A desinstalação verifica se há quarentena antes de remover a biblioteca. |
| P1 | licencas | GPT-6.2 Sol | [Inventário Windows](licencas-windows.csv) com 147 pacotes, incluindo a raiz. [Script de reprodução](inventariar-licencas.ps1) usa o arquivo de versões fixadas e o cache local. |
| P2 | relatorio | GPT-6.3 Astra | [Histórico](../src/apply/state/history.rs#L131) registra cada operação de restauração com identificação, horário, contagens e nomes relativos. Um arquivo ignorado por divergência também é pendente. Não some as duas categorias. |
| P2 | distincao | GPT-6.2 Sol | [Saúde do jogo](../src/ui/page/app.js#L467) separa resultados do backup e comparação atual, com totais por estado e hashes disponíveis. |
| Integração | integracao_final | GPT-6.3 Astra | Revisão das dependências entre as correções e testes integrados em dados isolados. |

## Como interpretar o painel

**Restaurado pelo backup** indica que o SkinLabs devolveu os bytes guardados. **Já igual ao backup** indica que não precisou regravá-los. Nenhum dos dois prova a procedência do arquivo anterior à criação da cópia.

**Coincide com a referência** indica igualdade com a cópia local registrada após o reparo do Riot Client em 30/12/2026, na versão compatível. Há referências para Global, UI e Audio. Para Map11, Map12 e os dois WADs da Briar, o hash atual pode ser calculado, mas falta uma referência independente. O app não cadastra automaticamente o conteúdo atual como original.

**Pendente** exige atenção. Se houver divergência de origem desconhecida, mantenha a pausa e use o reparo do Riot Client. Preserve o estado e os backups. Uma troca de versão pode manter registros em quarentena mesmo após um reparo legítimo. O painel não certifica a instalação pela Riot.

## Testes finais

A integração corrigiu o registro da partida observada durante a recuperação inicial em [jobs.rs](../src/ui/jobs.rs#L240). O [teste de recuperação](../src/ui/tests/recovery.rs) cobre a espera pelo encerramento, a pausa e a devolução dos arquivos em uma instalação simulada.

| Verificação | Resultado |
|---|---|
| `cargo test --locked -j 2 --quiet` | 471 testes de biblioteca e 5 do binário aprovados, 12 ignorados, zero falhas |
| `node --test plugin/test.mjs` | 8 aprovados |
| `node --check src/ui/page/app.js`, `cargo fmt --check`, `git diff --check` | Aprovados. Git avisou sobre a normalização de fim de linha em app.js |
| Inventário | 147 registros reproduzidos, idênticos ao CSV. Veja [licenças e pendências de distribuição](auditoria-licencas.md) |

## Limites

O histórico guarda até 200 eventos. A sessão é uma tentativa de restauração e pode haver várias tentativas na mesma partida. O histórico não substitui o estado de recuperação. A análise de licenças é um inventário técnico. A instalação, o UAC, as partidas reais e a publicação não fazem parte dos testes automatizados desta entrega.
