# CC Switch AutoHi

[English](README.md) | [简体中文](README_ZH.md) | [繁體中文](README_ZH-TW.md) | [日本語](README_JA.md) | [한국어](README_KO.md) | [Türkçe](README_TR.md) | [Русский](README_RU.md) | [Deutsch](README_DE.md) | Português-BR | [Histórico](CHANGELOG.md)

**4.0.67 · AutoHi.3 · Windows x64** · [Código do AutoHi](https://github.com/baituoo/cc-switch-autohi/tree/autohi)

O AutoHi é uma versão não oficial do [CC Switch v4.0.67](https://github.com/farion1231/cc-switch/blob/v4.0.67/README_BR.md) mantida por [baituoo](https://github.com/baituoo), sem vínculo com a equipe do CC Switch ou com a OpenAI.

**Antes de atualizar**, faça uma cópia da pasta de dados compartilhada. As versões 4.0.66 e 4.0.67 usam a versão 32 do banco de dados. Ao atualizar a partir da versão 8.3.0, o banco passa da versão 31 para a 32. Para voltar à 8.3.0, restaure a cópia anterior à atualização.

## Recursos

- Configure uma mensagem por conta após a renovação da cota, inclusive em lote. Mensagens temporárias permitem escolher o modelo e o esforço de raciocínio. Conversas selecionadas usam as configurações e permissões do Codex Desktop. Ative “Enviar uma vez” para voltar ao `hi` em segundo plano nas próximas renovações após o início da tarefa.
- **Mudar para esta conta quando o Codex estiver ocioso**　Ative a troca em ambas as contas e permita reiniciar na atual. Ao terminar as tarefas e a fila, o AutoHi troca a conta padrão, reinicia o Codex e mantém a sessão.
- Quando a conta atual atingir um dos limites, o AutoHi poderá mudar para outra conta participante com cota disponível nas duas janelas. Tem prioridade quem tem mais cota de cinco horas. Em caso de empate, vence a renovação mais próxima.
- Acompanhe a conta atual, a próxima conta, a fila de retomada e os motivos de falha na central de autorização. Para contas com o mesmo e-mail, o AutoHi mostra o nome do espaço de trabalho quando disponível.
- Após a troca, o AutoHi pode aguardar o fim das tarefas, reiniciar o perfil padrão do Codex e retomar as conversas interrompidas por falta de cota. A instrução padrão é `继续` e pode ser alterada. A retomada automática usa apenas o Codex para desktop.

## Instalação e uso

1. Feche outras cópias do CC Switch pela bandeja do sistema. Baixe o instalador MSI ou o ZIP portátil na [página de versões do AutoHi](https://github.com/baituoo/cc-switch-autohi/releases). As atualizações são manuais. Para compilar, veja o [guia de compilação](docs/AUTOHI_RELEASE.md).
2. Os arquivos não têm assinatura digital. Confira o SHA-256 em `SHA256SUMS.txt`. Execute o instalador ou extraia o ZIP e abra `cc-switch.exe` com `portable.ini` na mesma pasta.
3. Na central de autorização, abra as contas do ChatGPT e configure a automação. Para trocar de conta, ative a opção em pelo menos duas contas oficiais no modo direto. Configure a retomada na conta de origem. Mantenha o Codex e as sessões ativados. Consulte o [guia do AutoHi em chinês](docs/AUTOHI.md).

## Dados e permissões

O AutoHi, a versão portátil e o CC Switch original usam a mesma pasta de dados. Evite executar mais de uma cópia por vez. As configurações de automação existentes podem continuar ativas após a atualização.

Mensagens automáticas consomem cota. Uma mensagem temporária pode ser enviada por uma conta em segundo plano. Para enviar uma mensagem a uma conversa específica, o Codex Desktop deve estar conectado à conta correspondente. Revise as instruções antes da atualização, pois a tarefa pode alterar arquivos.

A retomada após a troca pode enviar o contexto anterior à nova conta. O Codex para desktop usa as permissões e as ferramentas da conversa e pode alterar arquivos. Use apenas contas e projetos autorizados e confira as regras de compartilhamento de dados.

## Licença e suporte

O projeto usa a [licença MIT](LICENSE). Consulte os [créditos e o aviso sobre esta versão](NOTICE.md). Para relatar problemas, use as [issues do AutoHi](https://github.com/baituoo/cc-switch-autohi/issues). Remova tokens, dados pessoais e conteúdo privado das conversas antes de publicar.
