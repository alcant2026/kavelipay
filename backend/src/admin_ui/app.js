'use strict';

const CHAVE_TOKEN = 'kavelipay_admin_token';

let token = sessionStorage.getItem(CHAVE_TOKEN) || '';
let abaAtual = 'visao';
let resumoAtual = null;
let calculadoraPreenchida = false;

const paginas = {
  usuarios: { limit: 50, offset: 0, busca: '' },
  transacoes: { limit: 50, offset: 0 },
  codigos: { limit: 50, offset: 0 },
};

const $ = (id) => document.getElementById(id);

function el(tag, classe, texto) {
  const no = document.createElement(tag);
  if (classe) no.className = classe;
  if (texto !== undefined && texto !== null) no.textContent = String(texto);
  return no;
}

function limpar(no) {
  while (no.firstChild) no.removeChild(no.firstChild);
}

function selo(texto, classe) {
  return el('span', 'selo' + (classe ? ' ' + classe : ''), texto);
}

function formatarInteiro(valor) {
  return new Intl.NumberFormat('pt-BR').format(Number(valor) || 0);
}

/** Formata string decimal do backend ("1234.50") em "R$ 1.234,50" sem float. */
function formatarDecimal(valor) {
  const bruto = String(valor === null || valor === undefined ? '0' : valor).trim();
  const negativo = bruto.startsWith('-');
  const limpo = negativo ? bruto.slice(1) : bruto;
  const partes = limpo.split('.');
  const inteiro = (partes[0] || '0').replace(/^0+(?=\d)/, '');
  const fracao = ((partes[1] || '') + '00').slice(0, 2);
  const inteiroFmt = inteiro.replace(/\B(?=(\d{3})+(?!\d))/g, '.');
  return `${negativo ? '-' : ''}R$ ${inteiroFmt},${fracao}`;
}

function formatarData(iso) {
  if (!iso) return '—';
  const data = new Date(iso);
  if (Number.isNaN(data.getTime())) return '—';
  return data.toLocaleString('pt-BR', {
    day: '2-digit', month: '2-digit', year: 'numeric',
    hour: '2-digit', minute: '2-digit',
  });
}

function formatarDataCurta(iso) {
  if (!iso) return '—';
  const data = new Date(iso);
  if (Number.isNaN(data.getTime())) return '—';
  return data.toLocaleDateString('pt-BR', { day: '2-digit', month: '2-digit' });
}

function dataIsoCurta(iso) {
  const partes = String(iso || '').split('-');
  return partes.length === 3 ? `${partes[2]}/${partes[1]}` : String(iso || '');
}

/** "9,90" / "9.90" / "R$ 9,90" → centavos inteiros; null se inválido. */
function centavosDe(texto) {
  const limpo = String(texto || '').trim().replace(/^R\$\s*/i, '');
  if (!/^\d{1,7}([,.]\d{1,2})?$/.test(limpo)) return null;
  const [inteiro, fracao = ''] = limpo.replace(',', '.').split('.');
  return Number(inteiro) * 100 + Number((fracao + '00').slice(0, 2));
}

function reaisDe(centavos) {
  const sinal = centavos < 0 ? '-' : '';
  const abs = Math.abs(Math.trunc(centavos));
  const inteiro = String(Math.floor(abs / 100)).replace(/\B(?=(\d{3})+(?!\d))/g, '.');
  const cent = String(abs % 100).padStart(2, '0');
  return `${sinal}R$ ${inteiro},${cent}`;
}

function inteiroNaoNegativo(texto) {
  const limpo = String(texto || '').trim();
  if (!/^\d+$/.test(limpo)) return null;
  const n = Number(limpo);
  return Number.isSafeInteger(n) && n <= 1000000 ? n : null;
}

function novaCelula(conteudo, classe) {
  const td = el('td', classe);
  if (conteudo instanceof Node) {
    td.append(conteudo);
  } else {
    td.textContent = conteudo === null || conteudo === undefined || conteudo === ''
      ? '—' : String(conteudo);
  }
  return td;
}

function novaLinha(celulas) {
  const tr = el('tr');
  celulas.forEach((celula) => {
    if (celula instanceof HTMLTableCellElement) tr.append(celula);
    else tr.append(novaCelula(celula));
  });
  return tr;
}

function linhaVazia(colunas, texto) {
  const tr = el('tr');
  const td = el('td', 'vazio', texto);
  td.colSpan = colunas;
  tr.append(td);
  return tr;
}

function linhaDetalhe(rotulo, valor) {
  const linha = el('div', 'detalhe-linha');
  linha.append(el('span', 'detalhe-rotulo', rotulo));
  const alvo = el('span', 'detalhe-valor');
  if (valor instanceof Node) alvo.append(valor);
  else alvo.textContent = valor === null || valor === undefined || valor === '' ? '—' : String(valor);
  linha.append(alvo);
  return linha;
}

function secaoDetalhe(texto) {
  return el('div', 'detalhe-secao', texto);
}

function limparErroGlobal() {
  const erro = $('erro-global');
  erro.hidden = true;
  erro.textContent = '';
}

function mostrarErroGlobal(mensagem) {
  const erro = $('erro-global');
  erro.textContent = mensagem;
  erro.hidden = false;
}

function mostrarLogin(mensagem) {
  token = '';
  sessionStorage.removeItem(CHAVE_TOKEN);
  resumoAtual = null;
  calculadoraPreenchida = false;
  abaAtual = 'visao';
  $('tela-app').hidden = true;
  $('tela-login').hidden = false;
  const erro = $('login-erro');
  if (mensagem) {
    erro.textContent = mensagem;
    erro.hidden = false;
  } else {
    erro.hidden = true;
    erro.textContent = '';
  }
  $('token-input').value = '';
  $('token-input').focus();
}

function tratarFalha(erro, alvo) {
  if (erro && erro.status === 401) {
    mostrarLogin(erro.message);
    return;
  }
  const mensagem = (erro && erro.message) || 'Erro inesperado.';
  if (alvo) {
    alvo.textContent = mensagem;
    alvo.hidden = false;
  } else {
    mostrarErroGlobal(mensagem);
  }
}

async function requisitar(caminho, opcoes = {}) {
  const cabecalhos = { 'X-Admin-Token': token };
  const corpo = opcoes.corpo;
  if (corpo !== undefined) cabecalhos['Content-Type'] = 'application/json';

  let resposta;
  try {
    resposta = await fetch(caminho, {
      method: opcoes.metodo || 'GET',
      headers: cabecalhos,
      body: corpo !== undefined ? JSON.stringify(corpo) : undefined,
    });
  } catch (e) {
    const erro = new Error('Não consegui falar com o servidor. Verifique a conexão e tente de novo.');
    erro.status = 0;
    throw erro;
  }

  if (resposta.status === 204) return null;

  const texto = await resposta.text();
  let dados = null;
  try {
    dados = texto ? JSON.parse(texto) : null;
  } catch (e) {
    dados = null;
  }

  if (!resposta.ok) {
    let mensagem = (dados && dados.message) || `Erro ${resposta.status}`;
    if (resposta.status === 503) {
      mensagem = 'ADMIN_TOKEN não está configurado no servidor.';
    } else if (resposta.status === 401) {
      mensagem = 'Token de administrador inválido.';
    }
    const erro = new Error(mensagem);
    erro.status = resposta.status;
    throw erro;
  }
  return dados;
}

/* ── Visão geral ─────────────────────────────────────────────────────── */

function criarKpi(titulo, valor, detalhe, destaque = false) {
  const artigo = el('article', 'kpi' + (destaque ? ' destaque' : ''));
  artigo.append(
    el('span', 'kpi-titulo', titulo),
    el('strong', 'kpi-valor', valor),
    el('span', 'kpi-detalhe', detalhe),
  );
  return artigo;
}

function renderizarGrafico(idContainer, serie, campoValor, campoPct, textoValor) {
  const cont = $(idContainer);
  limpar(cont);
  const legendaAnterior = cont.parentElement.querySelector('.grafico-legendas');
  if (legendaAnterior) legendaAnterior.remove();

  if (!serie || serie.length === 0) {
    cont.append(el('p', 'texto-suave pequeno', 'Sem dados no período.'));
    return;
  }

  serie.forEach((dia) => {
    const pct = Math.max(0, Math.min(100, Number(dia[campoPct]) || 0));
    const barra = el('div', 'grafico-barra' + (pct <= 0 ? ' zerada' : ''));
    barra.style.height = `${Math.max(2, pct)}%`;
    barra.title = `${dataIsoCurta(dia.data)}: ${textoValor(dia)}`;
    cont.append(barra);
  });

  const legenda = el('div', 'grafico-legendas');
  legenda.append(
    el('span', '', dataIsoCurta(serie[0].data)),
    el('span', '', dataIsoCurta(serie[serie.length - 1].data)),
  );
  cont.after(legenda);
}

function renderizarResumo(r) {
  resumoAtual = r;

  const kpis = $('kpis');
  limpar(kpis);
  kpis.append(
    criarKpi(
      'Usuários ativos',
      formatarInteiro(r.usuarios.ativos),
      `${formatarInteiro(r.usuarios.total)} cadastrados · +${formatarInteiro(r.usuarios.novos_30d)} em 30 dias`,
    ),
    criarKpi(
      'Assinaturas ativas',
      formatarInteiro(r.assinaturas.ativas),
      `${formatarInteiro(r.assinaturas.pagas)} pagas · ${formatarInteiro(r.assinaturas.vencendo_7d)} vencem em 7 dias`,
    ),
    criarKpi(
      'MRR estimado',
      formatarDecimal(r.assinaturas.mrr_estimado),
      `ARR estimado ${formatarDecimal(r.assinaturas.arr_estimado)}`,
      true,
    ),
    criarKpi(
      'Receita confirmada',
      formatarDecimal(r.receita.confirmada_total),
      `${formatarDecimal(r.receita.confirmada_30d)} em 30 dias · ${formatarInteiro(r.receita.checkouts_concluidos)} checkouts`,
    ),
    criarKpi(
      'Saldo total no ledger',
      formatarDecimal(r.ledger.saldo_total),
      `${formatarInteiro(r.ledger.carteiras)} carteiras · saldo demonstrativo`,
    ),
    criarKpi(
      'Transações no ledger',
      formatarInteiro(r.ledger.transacoes_total),
      `${formatarInteiro(r.ledger.transacoes_30d)} em 30 dias · volume ${formatarDecimal(r.ledger.volume_postado)}`,
    ),
  );

  renderizarGrafico(
    'grafico-usuarios',
    r.serie,
    'novos_usuarios',
    'usuarios_pct',
    (dia) => `${formatarInteiro(dia.novos_usuarios)} novo(s)`,
  );
  renderizarGrafico(
    'grafico-transacoes',
    r.serie,
    'transacoes',
    'transacoes_pct',
    (dia) => `${formatarInteiro(dia.transacoes)} transação(ões) · ${formatarDecimal(dia.volume)}`,
  );
  renderizarGrafico(
    'grafico-receita',
    r.serie,
    'receita',
    'receita_pct',
    (dia) => formatarDecimal(dia.receita),
  );

  const ledger = $('ledger-detalhes');
  limpar(ledger);
  ledger.append(
    linhaDetalhe('Carteiras', formatarInteiro(r.ledger.carteiras)),
    linhaDetalhe('Transações no total', formatarInteiro(r.ledger.transacoes_total)),
    linhaDetalhe('Transações nos últimos 30 dias', formatarInteiro(r.ledger.transacoes_30d)),
    linhaDetalhe('Volume postado', formatarDecimal(r.ledger.volume_postado)),
    linhaDetalhe('Saldo total (USER_AVAILABLE)', formatarDecimal(r.ledger.saldo_total)),
    linhaDetalhe('Débitos lançados', formatarDecimal(r.ledger.debitos)),
    linhaDetalhe('Créditos lançados', formatarDecimal(r.ledger.creditos)),
    linhaDetalhe(
      'Equilíbrio débitos = créditos',
      selo(r.ledger.equilibrado ? 'Equilibrado' : 'DIVERGENTE', r.ledger.equilibrado ? 'ok' : 'erro'),
    ),
  );

  const porTipo = $('ledger-por-tipo');
  limpar(porTipo);
  if (!r.ledger.por_tipo || r.ledger.por_tipo.length === 0) {
    porTipo.append(el('p', 'texto-suave pequeno', 'Nenhuma transação postada ainda.'));
  } else {
    const tabela = el('table');
    const thead = el('thead');
    const linhaCabecalho = el('tr');
    ['Tipo', 'Quantidade', 'Volume'].forEach((titulo) => linhaCabecalho.append(el('th', '', titulo)));
    thead.append(linhaCabecalho);
    const tbody = el('tbody');
    r.ledger.por_tipo.forEach((item) => {
      tbody.append(novaLinha([
        item.tipo,
        novaCelula(formatarInteiro(item.quantidade), 'numero'),
        novaCelula(formatarDecimal(item.volume), 'numero'),
      ]));
    });
    tabela.append(thead, tbody);
    porTipo.append(tabela);
  }

  const operacao = $('operacao-detalhes');
  limpar(operacao);
  operacao.append(
    secaoDetalhe('Cobranças'),
    linhaDetalhe('Total', formatarInteiro(r.cobrancas.total)),
    linhaDetalhe(
      'Situação',
      `${formatarInteiro(r.cobrancas.pendentes)} pendentes · ${formatarInteiro(r.cobrancas.recebidas)} recebidas · ${formatarInteiro(r.cobrancas.canceladas)} canceladas`,
    ),
    linhaDetalhe('Valor pendente', formatarDecimal(r.cobrancas.valor_pendente)),
    linhaDetalhe('Valor recebido', formatarDecimal(r.cobrancas.valor_recebido)),
    secaoDetalhe('Boletos'),
    linhaDetalhe('Total', formatarInteiro(r.boletos.total)),
    linhaDetalhe(
      'Situação',
      `${formatarInteiro(r.boletos.pendentes)} pendentes · ${formatarInteiro(r.boletos.pagos)} pagos · ${formatarInteiro(r.boletos.cancelados)} cancelados`,
    ),
    linhaDetalhe('Valor pendente', formatarDecimal(r.boletos.valor_pendente)),
    linhaDetalhe('Valor pago', formatarDecimal(r.boletos.valor_pago)),
    secaoDetalhe('Operação'),
    linhaDetalhe(
      'Vitrine de parceiros',
      `${formatarInteiro(r.parceiros.ativos)} ativa(s) de ${formatarInteiro(r.parceiros.total)}`,
    ),
    linhaDetalhe(
      'Códigos de ativação',
      `${formatarInteiro(r.codigos.disponiveis)} disponíveis · ${formatarInteiro(r.codigos.usados)} usados · ${formatarInteiro(r.codigos.expirados)} expirados`,
    ),
  );

  const receita = $('receita-detalhes');
  limpar(receita);
  const provedores = (r.assinaturas.por_provedor || [])
    .map((p) => `${p.provedor}/${p.plano}: ${formatarInteiro(p.quantidade)}`)
    .join(' · ');
  receita.append(
    secaoDetalhe('Assinaturas vigentes'),
    linhaDetalhe('Ativas no total', formatarInteiro(r.assinaturas.ativas)),
    linhaDetalhe('Pagas (Mercado Pago/Play)', formatarInteiro(r.assinaturas.pagas)),
    linhaDetalhe('Por provedor', provedores || '—'),
    linhaDetalhe('Vencendo em 7 dias', formatarInteiro(r.assinaturas.vencendo_7d)),
    linhaDetalhe('MRR estimado', formatarDecimal(r.assinaturas.mrr_estimado)),
    linhaDetalhe('ARR estimado', formatarDecimal(r.assinaturas.arr_estimado)),
    secaoDetalhe('Receita Mercado Pago'),
    linhaDetalhe('Checkouts criados', formatarInteiro(r.receita.checkouts_criados)),
    linhaDetalhe('Checkouts concluídos', formatarInteiro(r.receita.checkouts_concluidos)),
    linhaDetalhe('Receita confirmada total', formatarDecimal(r.receita.confirmada_total)),
    linhaDetalhe('Receita confirmada 30 dias', formatarDecimal(r.receita.confirmada_30d)),
    linhaDetalhe('Ticket médio', formatarDecimal(r.receita.ticket_medio)),
  );

  if (calculadoraPreenchida) atualizarCalculadora();
}

function marcarAtualizado(iso) {
  $('atualizado-em').textContent = `Atualizado em ${formatarData(iso)}`;
}

async function carregarResumo() {
  limparErroGlobal();
  try {
    const r = await requisitar('/admin/resumo');
    renderizarResumo(r);
    marcarAtualizado(r.gerado_em);
  } catch (e) {
    tratarFalha(e);
  }
}

/* ── Usuários ────────────────────────────────────────────────────────── */

async function carregarUsuarios() {
  limparErroGlobal();
  const p = paginas.usuarios;
  $('usuarios-info').textContent = 'Carregando…';
  try {
    const params = new URLSearchParams({ limit: String(p.limit), offset: String(p.offset) });
    if (p.busca) params.set('busca', p.busca);
    const dados = await requisitar('/admin/usuarios?' + params.toString());
    renderizarUsuarios(dados);
  } catch (e) {
    $('usuarios-info').textContent = '';
    tratarFalha(e);
  }
}

function renderizarUsuarios(dados) {
  const tbody = $('usuarios-corpo');
  limpar(tbody);

  if (!dados.itens.length) {
    tbody.append(linhaVazia(8, 'Nenhum usuário encontrado.'));
  } else {
    dados.itens.forEach((u) => {
      const statusTexto = u.deletado ? 'Excluído' : (u.status === 'ACTIVE' ? 'Ativo' : u.status);
      const tdStatus = novaCelula(
        selo(statusTexto, u.status === 'ACTIVE' && !u.deletado ? 'ok' : 'aviso'),
      );

      const tdAssinatura = novaCelula();
      if (u.assinatura_vigente) {
        tdAssinatura.append(selo('Premium ' + (u.plano || ''), 'ok'));
      } else if (u.plano) {
        tdAssinatura.append(selo(`${u.plano} · ${(u.assinatura_status || 'inativa').toLowerCase()}`, 'aviso'));
      } else {
        tdAssinatura.textContent = 'Grátis';
      }

      const tdMp = novaCelula(selo(u.mp_conectado ? 'Conectado' : 'Não', u.mp_conectado ? 'ok' : ''));
      const tdCarteira = novaCelula(
        u.carteira_status
          ? selo(u.carteira_status, u.carteira_status === 'ACTIVE' ? 'info' : 'aviso')
          : '—',
      );

      tbody.append(novaLinha([
        u.email,
        u.nome || '—',
        formatarData(u.criado_em),
        tdStatus,
        tdAssinatura,
        tdMp,
        novaCelula(formatarDecimal(u.saldo), 'numero'),
        tdCarteira,
      ]));
    });
  }

  const inicio = dados.total === 0 ? 0 : dados.offset + 1;
  const fim = Math.min(dados.offset + dados.itens.length, dados.total);
  const buscaTexto = dados.busca ? ` · busca: “${dados.busca}”` : '';
  $('usuarios-info').textContent =
    `${formatarInteiro(dados.total)} usuário(s) · mostrando ${formatarInteiro(inicio)}–${formatarInteiro(fim)}${buscaTexto}`;

  const pagina = Math.floor(dados.offset / dados.limit) + 1;
  const totalPaginas = Math.max(1, Math.ceil(dados.total / dados.limit));
  $('usuarios-pagina').textContent = `Página ${pagina} de ${totalPaginas}`;
  $('usuarios-anterior').disabled = dados.offset <= 0;
  $('usuarios-proxima').disabled = dados.offset + dados.limit >= dados.total;
}

/* ── Transações ──────────────────────────────────────────────────────── */

async function carregarTransacoes() {
  limparErroGlobal();
  const p = paginas.transacoes;
  $('transacoes-info').textContent = 'Carregando…';
  try {
    const dados = await requisitar(
      `/admin/transacoes?limit=${p.limit}&offset=${p.offset}`,
    );
    renderizarTransacoes(dados);
  } catch (e) {
    $('transacoes-info').textContent = '';
    tratarFalha(e);
  }
}

function renderizarTransacoes(dados) {
  const tbody = $('transacoes-corpo');
  limpar(tbody);

  if (!dados.itens.length) {
    tbody.append(linhaVazia(6, 'Nenhuma transação no ledger.'));
  } else {
    dados.itens.forEach((t) => {
      const classeStatus = t.status === 'POSTED' ? 'ok' : (t.status === 'PENDING' ? 'aviso' : 'erro');
      tbody.append(novaLinha([
        formatarData(t.criado_em),
        t.email,
        selo(t.tipo, 'info'),
        t.descricao || '—',
        novaCelula(formatarDecimal(t.valor), 'numero'),
        novaCelula(selo(t.status, classeStatus)),
      ]));
    });
  }

  const inicio = dados.total === 0 ? 0 : dados.offset + 1;
  const fim = Math.min(dados.offset + dados.itens.length, dados.total);
  $('transacoes-info').textContent =
    `${formatarInteiro(dados.total)} transação(ões) · mostrando ${formatarInteiro(inicio)}–${formatarInteiro(fim)}`;

  const pagina = Math.floor(dados.offset / dados.limit) + 1;
  const totalPaginas = Math.max(1, Math.ceil(dados.total / dados.limit));
  $('transacoes-pagina').textContent = `Página ${pagina} de ${totalPaginas}`;
  $('transacoes-anterior').disabled = dados.offset <= 0;
  $('transacoes-proxima').disabled = dados.offset + dados.limit >= dados.total;
}

/* ── Códigos de ativação ─────────────────────────────────────────────── */

async function carregarCodigos() {
  limparErroGlobal();
  const p = paginas.codigos;
  $('codigos-info').textContent = 'Carregando…';
  try {
    const dados = await requisitar(`/admin/codigos?limit=${p.limit}&offset=${p.offset}`);
    renderizarCodigos(dados);
  } catch (e) {
    $('codigos-info').textContent = '';
    tratarFalha(e);
  }
}

function renderizarCodigos(dados) {
  const tbody = $('codigos-corpo');
  limpar(tbody);

  if (!dados.itens.length) {
    tbody.append(linhaVazia(6, 'Nenhum código emitido.'));
  } else {
    dados.itens.forEach((c) => {
      let situacao;
      if (c.usado_em) situacao = selo('Usado', 'info');
      else if (c.disponivel) situacao = selo('Disponível', 'ok');
      else situacao = selo('Expirado', 'aviso');

      const usado = c.usado_em
        ? `${c.usado_por_email || 'usuário'} em ${formatarData(c.usado_em)}`
        : '—';

      tbody.append(novaLinha([
        selo(c.plano, 'info'),
        novaCelula(formatarInteiro(c.dias), 'numero'),
        formatarData(c.criado_em),
        formatarData(c.expira_em),
        usado,
        novaCelula(situacao),
      ]));
    });
  }

  const inicio = dados.total === 0 ? 0 : dados.offset + 1;
  const fim = Math.min(dados.offset + dados.itens.length, dados.total);
  $('codigos-info').textContent =
    `${formatarInteiro(dados.total)} código(s) · mostrando ${formatarInteiro(inicio)}–${formatarInteiro(fim)}`;

  const pagina = Math.floor(dados.offset / dados.limit) + 1;
  const totalPaginas = Math.max(1, Math.ceil(dados.total / dados.limit));
  $('codigos-pagina').textContent = `Página ${pagina} de ${totalPaginas}`;
  $('codigos-anterior').disabled = dados.offset <= 0;
  $('codigos-proxima').disabled = dados.offset + dados.limit >= dados.total;
}

/* ── Parceiros ───────────────────────────────────────────────────────── */

async function carregarParceiros() {
  limparErroGlobal();
  $('parceiros-info').textContent = 'Carregando…';
  try {
    const dados = await requisitar('/admin/parceiros');
    renderizarParceiros(dados);
  } catch (e) {
    $('parceiros-info').textContent = '';
    tratarFalha(e);
  }
}

function renderizarParceiros(dados) {
  const tbody = $('parceiros-corpo');
  limpar(tbody);

  if (!dados.itens.length) {
    tbody.append(linhaVazia(6, 'Nenhuma oferta cadastrada.'));
  } else {
    dados.itens.forEach((o) => {
      const tdLink = novaCelula();
      if (String(o.destino_url || '').startsWith('https://')) {
        const link = el('a', 'link', 'Abrir loja');
        link.href = o.destino_url;
        link.target = '_blank';
        link.rel = 'noopener noreferrer';
        link.title = o.destino_url;
        tdLink.append(link);
      } else {
        tdLink.textContent = '—';
      }

      const tdAcao = novaCelula();
      if (o.ativo) {
        const botao = el('button', 'botao perigo pequeno', 'Desativar');
        botao.type = 'button';
        botao.addEventListener('click', () => desativarParceiro(o));
        tdAcao.append(botao);
      } else {
        tdAcao.textContent = '—';
      }

      tbody.append(novaLinha([
        o.loja,
        o.titulo,
        tdLink,
        formatarData(o.criado_em),
        novaCelula(selo(o.ativo ? 'Ativa' : 'Desativada', o.ativo ? 'ok' : 'aviso')),
        tdAcao,
      ]));
    });
  }

  const ativas = dados.itens.filter((o) => o.ativo).length;
  $('parceiros-info').textContent =
    `${formatarInteiro(ativas)} oferta(s) ativa(s) · ${formatarInteiro(dados.itens.length)} no total`;
}

async function desativarParceiro(oferta) {
  const erro = $('parceiro-erro');
  const sucesso = $('parceiro-sucesso');
  erro.hidden = true;
  sucesso.hidden = true;
  if (!window.confirm(`Desativar a oferta "${oferta.titulo}"? Ela some da vitrine do app.`)) return;

  try {
    await requisitar('/admin/parceiros/' + encodeURIComponent(oferta.id), { metodo: 'DELETE' });
    sucesso.textContent = `Oferta "${oferta.titulo}" desativada. Ela não aparece mais na vitrine do app.`;
    sucesso.hidden = false;
    await carregarParceiros();
  } catch (e) {
    tratarFalha(e, erro);
  }
}

/* ── Calculadora ─────────────────────────────────────────────────────── */

function prepararCalculadora() {
  if (!calculadoraPreenchida && resumoAtual) {
    $('calc-preco-mensal').value = String(resumoAtual.precos.mensal).replace('.', ',');
    $('calc-preco-anual').value = String(resumoAtual.precos.anual).replace('.', ',');
    $('calc-qtd-mensal').value = String(resumoAtual.assinaturas.mensal_pagas || 0);
    $('calc-qtd-anual').value = String(resumoAtual.assinaturas.anual_pagas || 0);
    calculadoraPreenchida = true;
  }
  atualizarCalculadora();
}

function atualizarCalculadora() {
  const erro = $('calc-erro');
  const cont = $('calc-resultado');
  const referencia = $('calc-referencia');
  erro.hidden = true;
  limpar(cont);

  const precoMensal = centavosDe($('calc-preco-mensal').value);
  const precoAnual = centavosDe($('calc-preco-anual').value);
  const qtdMensal = inteiroNaoNegativo($('calc-qtd-mensal').value);
  const qtdAnual = inteiroNaoNegativo($('calc-qtd-anual').value);

  if (precoMensal === null || precoAnual === null) {
    erro.textContent = 'Preço inválido. Use algo como 9,90 ou 79,90.';
    erro.hidden = false;
    if (resumoAtual) {
      referencia.textContent = `Referência do banco: MRR estimado ${formatarDecimal(resumoAtual.assinaturas.mrr_estimado)} e ARR estimado ${formatarDecimal(resumoAtual.assinaturas.arr_estimado)}.`;
    }
    return;
  }
  if (qtdMensal === null || qtdAnual === null) {
    erro.textContent = 'Quantidade de assinantes precisa ser um inteiro entre 0 e 1.000.000.';
    erro.hidden = false;
    return;
  }

  const receitaMensaisAno = precoMensal * 12 * qtdMensal;
  const receitaAnuaisAno = precoAnual * qtdAnual;
  const arr = receitaMensaisAno + receitaAnuaisAno;
  const mrr = precoMensal * qtdMensal + Math.round((precoAnual * qtdAnual) / 12);
  const totalAssinantes = qtdMensal + qtdAnual;
  const ticketAnual = totalAssinantes > 0 ? Math.round(arr / totalAssinantes) : 0;

  cont.append(
    linhaDetalhe('Assinantes pagos', formatarInteiro(totalAssinantes)),
    linhaDetalhe('MRR estimado', reaisDe(mrr)),
    linhaDetalhe('ARR / receita anual', reaisDe(arr)),
    linhaDetalhe('Receita anual dos mensais', reaisDe(receitaMensaisAno)),
    linhaDetalhe('Receita anual dos anuais', reaisDe(receitaAnuaisAno)),
    linhaDetalhe('Ticket médio anual', reaisDe(ticketAnual)),
  );

  if (resumoAtual) {
    referencia.textContent =
      `Hoje no banco: ${formatarInteiro(resumoAtual.assinaturas.pagas)} assinatura(s) paga(s) ativa(s) ` +
      `→ MRR estimado ${formatarDecimal(resumoAtual.assinaturas.mrr_estimado)} e ` +
      `ARR estimado ${formatarDecimal(resumoAtual.assinaturas.arr_estimado)}.`;
  } else {
    referencia.textContent = '';
  }
}

/* ── Navegação e carga inicial ───────────────────────────────────────── */

function ativarAbaVisual(nome) {
  abaAtual = nome;
  document.querySelectorAll('.aba').forEach((botao) => {
    botao.classList.toggle('ativa', botao.dataset.aba === nome);
    botao.setAttribute('aria-current', botao.dataset.aba === nome ? 'page' : 'false');
  });
  document.querySelectorAll('.aba-painel').forEach((painel) => {
    painel.hidden = painel.id !== 'aba-' + nome;
  });
  limparErroGlobal();
}

async function carregarAba(nome) {
  if (nome === 'visao') return carregarResumo();
  if (nome === 'usuarios') return carregarUsuarios();
  if (nome === 'transacoes') return carregarTransacoes();
  if (nome === 'codigos') return carregarCodigos();
  if (nome === 'parceiros') return carregarParceiros();
  if (nome === 'calculadora') {
    if (!resumoAtual) await carregarResumo();
    prepararCalculadora();
  }
}

function irParaAba(nome) {
  ativarAbaVisual(nome);
  carregarAba(nome);
}

function registrarEventos() {
  $('form-login').addEventListener('submit', async (ev) => {
    ev.preventDefault();
    const erro = $('login-erro');
    const botao = $('btn-entrar');
    const valor = $('token-input').value.trim();
    erro.hidden = true;
    if (!valor) {
      erro.textContent = 'Informe o token do administrador.';
      erro.hidden = false;
      return;
    }
    token = valor;
    botao.disabled = true;
    botao.textContent = 'Entrando…';
    try {
      const r = await requisitar('/admin/resumo');
      sessionStorage.setItem(CHAVE_TOKEN, token);
      $('token-input').value = '';
      $('tela-login').hidden = true;
      $('tela-app').hidden = false;
      renderizarResumo(r);
      marcarAtualizado(r.gerado_em);
      ativarAbaVisual('visao');
    } catch (e) {
      token = '';
      erro.textContent = e.message;
      erro.hidden = false;
    } finally {
      botao.disabled = false;
      botao.textContent = 'Entrar';
    }
  });

  document.querySelectorAll('.aba').forEach((botao) => {
    botao.addEventListener('click', () => irParaAba(botao.dataset.aba));
  });

  $('btn-sair').addEventListener('click', () => mostrarLogin());

  $('btn-atualizar').addEventListener('click', async () => {
    const botao = $('btn-atualizar');
    botao.disabled = true;
    botao.textContent = 'Atualizando…';
    try {
      await carregarResumo();
      if (abaAtual !== 'visao') {
        if (abaAtual === 'calculadora') atualizarCalculadora();
        else await carregarAba(abaAtual);
      }
    } finally {
      botao.disabled = false;
      botao.textContent = 'Atualizar';
    }
  });

  // Usuários
  $('form-busca-usuarios').addEventListener('submit', (ev) => {
    ev.preventDefault();
    paginas.usuarios.busca = $('busca-usuarios').value.trim();
    paginas.usuarios.offset = 0;
    carregarUsuarios();
  });

  let timerBusca;
  $('busca-usuarios').addEventListener('input', () => {
    clearTimeout(timerBusca);
    timerBusca = setTimeout(() => {
      paginas.usuarios.busca = $('busca-usuarios').value.trim();
      paginas.usuarios.offset = 0;
      if (abaAtual === 'usuarios') carregarUsuarios();
    }, 350);
  });

  $('usuarios-anterior').addEventListener('click', () => {
    const p = paginas.usuarios;
    p.offset = Math.max(0, p.offset - p.limit);
    carregarUsuarios();
  });
  $('usuarios-proxima').addEventListener('click', () => {
    paginas.usuarios.offset += paginas.usuarios.limit;
    carregarUsuarios();
  });

  // Transações
  $('transacoes-anterior').addEventListener('click', () => {
    const p = paginas.transacoes;
    p.offset = Math.max(0, p.offset - p.limit);
    carregarTransacoes();
  });
  $('transacoes-proxima').addEventListener('click', () => {
    paginas.transacoes.offset += paginas.transacoes.limit;
    carregarTransacoes();
  });

  // Códigos
  $('form-codigo').addEventListener('submit', async (ev) => {
    ev.preventDefault();
    const erro = $('codigo-erro');
    const resultado = $('codigo-resultado');
    const botao = ev.target.querySelector('button[type="submit"]');
    erro.hidden = true;
    resultado.hidden = true;

    const corpo = { plano: $('codigo-plano').value };
    const diasTexto = $('codigo-dias').value.trim();
    if (diasTexto) {
      const dias = Number(diasTexto);
      if (!Number.isInteger(dias) || dias < 1 || dias > 400) {
        erro.textContent = 'Dias precisa ser um inteiro entre 1 e 400.';
        erro.hidden = false;
        return;
      }
      corpo.dias = dias;
    }

    botao.disabled = true;
    botao.textContent = 'Gerando…';
    try {
      const dados = await requisitar('/admin/assinaturas/codigos', { metodo: 'POST', corpo });
      $('codigo-gerado').value = dados.codigo;
      resultado.hidden = false;
      $('codigo-dias').value = '';
      paginas.codigos.offset = 0;
      await carregarCodigos();
    } catch (e) {
      tratarFalha(e, erro);
    } finally {
      botao.disabled = false;
      botao.textContent = 'Gerar código';
    }
  });

  $('codigos-anterior').addEventListener('click', () => {
    const p = paginas.codigos;
    p.offset = Math.max(0, p.offset - p.limit);
    carregarCodigos();
  });
  $('codigos-proxima').addEventListener('click', () => {
    paginas.codigos.offset += paginas.codigos.limit;
    carregarCodigos();
  });

  $('btn-copiar-codigo').addEventListener('click', async () => {
    const campo = $('codigo-gerado');
    if (!campo.value) return;
    try {
      await navigator.clipboard.writeText(campo.value);
    } catch (e) {
      campo.select();
      try { document.execCommand('copy'); } catch (e2) { /* seleção fica na tela */ }
    }
    const botao = $('btn-copiar-codigo');
    const texto = botao.textContent;
    botao.textContent = 'Copiado!';
    setTimeout(() => { botao.textContent = texto; }, 1500);
  });

  // Parceiros
  $('form-parceiro').addEventListener('submit', async (ev) => {
    ev.preventDefault();
    const erro = $('parceiro-erro');
    const sucesso = $('parceiro-sucesso');
    const botao = ev.target.querySelector('button[type="submit"]');
    erro.hidden = true;
    sucesso.hidden = true;

    const corpo = { link: $('parceiro-link').value.trim() };
    const loja = $('parceiro-loja').value.trim();
    const titulo = $('parceiro-titulo').value.trim();
    const imagem = $('parceiro-imagem').value.trim();
    if (loja) corpo.loja = loja;
    if (titulo) corpo.titulo = titulo;
    if (imagem) corpo.imagem = imagem;

    if (!corpo.link.startsWith('https://')) {
      erro.textContent = 'O link precisa começar com https://.';
      erro.hidden = false;
      return;
    }

    botao.disabled = true;
    botao.textContent = 'Cadastrando…';
    try {
      const dados = await requisitar('/admin/parceiros', { metodo: 'POST', corpo });
      sucesso.textContent = `Oferta "${dados.titulo}" cadastrada e disponível na vitrine.`;
      sucesso.hidden = false;
      $('form-parceiro').reset();
      await carregarParceiros();
    } catch (e) {
      tratarFalha(e, erro);
    } finally {
      botao.disabled = false;
      botao.textContent = 'Cadastrar oferta';
    }
  });

  // Calculadora
  $('form-calculadora').addEventListener('submit', (ev) => ev.preventDefault());
  ['calc-preco-mensal', 'calc-preco-anual', 'calc-qtd-mensal', 'calc-qtd-anual']
    .forEach((id) => $(id).addEventListener('input', atualizarCalculadora));
}

async function iniciar() {
  if (!token) {
    mostrarLogin();
    return;
  }
  try {
    const r = await requisitar('/admin/resumo');
    $('tela-login').hidden = true;
    $('tela-app').hidden = false;
    renderizarResumo(r);
    marcarAtualizado(r.gerado_em);
    ativarAbaVisual('visao');
  } catch (e) {
    const mensagem = e.status === 401
      ? 'Sessão anterior inválida. Informe o token novamente.'
      : e.message;
    mostrarLogin(mensagem);
  }
}

registrarEventos();
iniciar();
