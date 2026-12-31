# Report templates

Fourteen finished reports, in English and French, and [a report to take ideas from](inspiration.md). Each has pages,
measures, a theme and invented data that ends last month, so you see at once what you will get.

- [Use one](#use-one)
- [Put your own data in it](#put-your-own-data-in-it)
- [Gallery](#gallery)
- [Limits](#limits)

| Id | Category | English name |
|---|---|---|
| [`retail`](#retail) | Sales and marketing | Retail executive |
| [`sales-pipeline`](#sales-pipeline) | Sales and marketing | Sales pipeline |
| [`marketing-campaigns`](#marketing-campaigns) | Sales and marketing | Marketing campaigns |
| [`finance-pnl`](#finance-pnl) | Finance | Finance P&L |
| [`cash-flow`](#cash-flow) | Finance | Cash and receivables |
| [`saas-metrics`](#saas-metrics) | Finance | SaaS metrics |
| [`supply-chain`](#supply-chain) | Operations | Supply chain |
| [`plant`](#plant) | Operations | Plant performance |
| [`energy`](#energy) | Operations | Energy and utilities |
| [`project-portfolio`](#project-portfolio) | Operations | Project portfolio |
| [`support`](#support) | Operations | Customer support |
| [`people-analytics`](#people-analytics) | People | People analytics |
| [`care`](#care) | Public and non-profit | Hospital operations (with phone layouts) |
| [`charity`](#charity) | Public and non-profit | Donations and grants |
| [`inspiration`](#inspiration) | Ideas | Inspiration (every visual in its variants) |


## Use one

In the app: **File › Home**, then click a picture. [Start from a template](guide/template.md) follows the whole way.

On the command line, with the id of the table above:

```sh
bicraft-cli run --cmd 'template.new={"id": "retail", "lang": "fr"}' --cmd 'file.save_as={"path": "Magasins.pbip"}'
```

| Parameter | Does | At first |
|---|---|---|
| `id` | which template | – |
| `lang` | `en` or `fr` | the language of the session |
| `name` | the name of the model | the template's |
| `variant` | another layout: `phone`, for Hospital operations | none |
| `as_of` | the day the data is moved to, `YYYY-MM-DD` | today |

`template.list` gives the templates with their pages.

## Put your own data in it

The **Data** pane says of each table what a row is, and whether to replace it, set it or keep it.

1. Replace the rows of the tables of facts (`Sales`, `Ticket`…) and the lists they point to (`Store`, `Agent`…). Keep the
   names of the columns and their types: the measures and pages follow the names.
2. Keep the codes that a description names, such as `REV` for revenue: the measures read them.
3. Make the table `Date` again if your dates go past it. It must hold every day.
4. Set your targets in the hidden table `Targets` or `Settings`.
5. A colour given to a value by its name goes back to the theme's when the name changes: set it again.

## Limits

- The dates move by whole months, weeks or years, so that each comparison stays right: the data can end some days
  before the end of last month.
- Thirteen of the templates were opened in Power BI Desktop. Inspiration and Cash and receivables were not, nor the
  others since a last change to their look.

How a template is written, and how to add one: [templates, for developers](dev/templates.md).

## Gallery

Every page in English, drawn by BIcraft with invented data. Each block ends with the command that makes it a project;
`"lang": "fr"` gives the French one.

<a id="retail"></a>

### Retail executive

Sales and marketing · `retail` · Sales, margin and tickets by month, store and channel, against last year.

<table>
  <tr>
    <td width="50%" align="center"><img src="images/templates/retail-1.png" alt="Retail executive template, page 1 of 2: Overview, drawn by BIcraft's renderer" width="100%"><br><sub>1. Overview</sub></td>
    <td width="50%" align="center"><img src="images/templates/retail-2.png" alt="Retail executive template, page 2 of 2: Stores, drawn by BIcraft's renderer" width="100%"><br><sub>2. Stores</sub></td>
  </tr>
</table>

```sh
bicraft-cli run --cmd 'template.new={"id": "retail", "lang": "en"}' --cmd 'file.save_as={"path": "Retail.pbip"}'
```

<a id="sales-pipeline"></a>

### Sales pipeline

Sales and marketing · `sales-pipeline` · Open pipeline by stage, coverage and attainment by rep, and the quarter's forecast.

<table>
  <tr>
    <td width="50%" align="center"><img src="images/templates/sales-pipeline-1.png" alt="Sales pipeline template, page 1 of 2: Pipeline, drawn by BIcraft's renderer" width="100%"><br><sub>1. Pipeline</sub></td>
    <td width="50%" align="center"><img src="images/templates/sales-pipeline-2.png" alt="Sales pipeline template, page 2 of 2: Forecast, drawn by BIcraft's renderer" width="100%"><br><sub>2. Forecast</sub></td>
  </tr>
</table>

```sh
bicraft-cli run --cmd 'template.new={"id": "sales-pipeline", "lang": "en"}' --cmd 'file.save_as={"path": "Pipeline.pbip"}'
```

<a id="marketing-campaigns"></a>

### Marketing campaigns

Sales and marketing · `marketing-campaigns` · Spend, leads, pipeline and revenue by campaign and channel, year on year.

<table>
  <tr>
    <td width="50%" align="center"><img src="images/templates/marketing-campaigns-1.png" alt="Marketing campaigns template, page 1 of 2: Performance, drawn by BIcraft's renderer" width="100%"><br><sub>1. Performance</sub></td>
    <td width="50%" align="center"><img src="images/templates/marketing-campaigns-2.png" alt="Marketing campaigns template, page 2 of 2: Channel mix, drawn by BIcraft's renderer" width="100%"><br><sub>2. Channel mix</sub></td>
  </tr>
</table>

```sh
bicraft-cli run --cmd 'template.new={"id": "marketing-campaigns", "lang": "en"}' --cmd 'file.save_as={"path": "Campaigns.pbip"}'
```

<a id="finance-pnl"></a>

### Finance P&L

Finance · `finance-pnl` · Profit and loss by account and department, with budget against actual to date.

<table>
  <tr>
    <td width="50%" align="center"><img src="images/templates/finance-pnl-1.png" alt="Finance P&amp;L template, page 1 of 2: Profit and loss, drawn by BIcraft's renderer" width="100%"><br><sub>1. Profit and loss</sub></td>
    <td width="50%" align="center"><img src="images/templates/finance-pnl-2.png" alt="Finance P&amp;L template, page 2 of 2: Budget vs actual, drawn by BIcraft's renderer" width="100%"><br><sub>2. Budget vs actual</sub></td>
  </tr>
</table>

```sh
bicraft-cli run --cmd 'template.new={"id": "finance-pnl", "lang": "en"}' --cmd 'file.save_as={"path": "Finance.pbip"}'
```

<a id="cash-flow"></a>

### Cash and receivables

Finance · `cash-flow` · Bank balance and its thirteen-week forecast, late invoices and who to call first.

<table>
  <tr>
    <td width="50%" align="center"><img src="images/templates/cash-flow-1.png" alt="Cash and receivables template, page 1 of 2: Cash, drawn by BIcraft's renderer" width="100%"><br><sub>1. Cash</sub></td>
    <td width="50%" align="center"><img src="images/templates/cash-flow-2.png" alt="Cash and receivables template, page 2 of 2: Receivables, drawn by BIcraft's renderer" width="100%"><br><sub>2. Receivables</sub></td>
  </tr>
</table>

```sh
bicraft-cli run --cmd 'template.new={"id": "cash-flow", "lang": "en"}' --cmd 'file.save_as={"path": "Cash.pbip"}'
```

<a id="saas-metrics"></a>

### SaaS metrics

Finance · `saas-metrics` · Recurring revenue, its movements and net retention by signup cohort.

<table>
  <tr>
    <td width="50%" align="center"><img src="images/templates/saas-metrics-1.png" alt="SaaS metrics template, page 1 of 2: Recurring revenue, drawn by BIcraft's renderer" width="100%"><br><sub>1. Recurring revenue</sub></td>
    <td width="50%" align="center"><img src="images/templates/saas-metrics-2.png" alt="SaaS metrics template, page 2 of 2: Cohorts, drawn by BIcraft's renderer" width="100%"><br><sub>2. Cohorts</sub></td>
  </tr>
</table>

```sh
bicraft-cli run --cmd 'template.new={"id": "saas-metrics", "lang": "en"}' --cmd 'file.save_as={"path": "SaaS.pbip"}'
```

<a id="supply-chain"></a>

### Supply chain

Operations · `supply-chain` · Weekly on time in full, stock cover and stock-outs, and supplier delays and scores.

<table>
  <tr>
    <td width="50%" align="center"><img src="images/templates/supply-chain-1.png" alt="Supply chain template, page 1 of 2: Operations, drawn by BIcraft's renderer" width="100%"><br><sub>1. Operations</sub></td>
    <td width="50%" align="center"><img src="images/templates/supply-chain-2.png" alt="Supply chain template, page 2 of 2: Suppliers, drawn by BIcraft's renderer" width="100%"><br><sub>2. Suppliers</sub></td>
  </tr>
</table>

```sh
bicraft-cli run --cmd 'template.new={"id": "supply-chain", "lang": "en"}' --cmd 'file.save_as={"path": "SupplyChain.pbip"}'
```

<a id="plant"></a>

### Plant performance

Operations · `plant` · Overall equipment effectiveness by line and shift, downtime causes, scrap and yield.

<table>
  <tr>
    <td width="50%" align="center"><img src="images/templates/plant-1.png" alt="Plant performance template, page 1 of 2: Line performance, drawn by BIcraft's renderer" width="100%"><br><sub>1. Line performance</sub></td>
    <td width="50%" align="center"><img src="images/templates/plant-2.png" alt="Plant performance template, page 2 of 2: Downtime and quality, drawn by BIcraft's renderer" width="100%"><br><sub>2. Downtime and quality</sub></td>
  </tr>
</table>

```sh
bicraft-cli run --cmd 'template.new={"id": "plant", "lang": "en"}' --cmd 'file.save_as={"path": "Plant.pbip"}'
```

<a id="energy"></a>

### Energy and utilities

Operations · `energy` · Electricity and gas use by site against forecast and weather, peaks, cost and carbon.

<table>
  <tr>
    <td width="50%" align="center"><img src="images/templates/energy-1.png" alt="Energy and utilities template, page 1 of 2: Consumption, drawn by BIcraft's renderer" width="100%"><br><sub>1. Consumption</sub></td>
    <td width="50%" align="center"><img src="images/templates/energy-2.png" alt="Energy and utilities template, page 2 of 2: Cost and carbon, drawn by BIcraft's renderer" width="100%"><br><sub>2. Cost and carbon</sub></td>
  </tr>
</table>

```sh
bicraft-cli run --cmd 'template.new={"id": "energy", "lang": "en"}' --cmd 'file.save_as={"path": "Energy.pbip"}'
```

<a id="project-portfolio"></a>

### Project portfolio

Operations · `project-portfolio` · Project schedule and milestones, budget against cost, performance indices and risks.

<table>
  <tr>
    <td width="50%" align="center"><img src="images/templates/project-portfolio-1.png" alt="Project portfolio template, page 1 of 2: Schedule, drawn by BIcraft's renderer" width="100%"><br><sub>1. Schedule</sub></td>
    <td width="50%" align="center"><img src="images/templates/project-portfolio-2.png" alt="Project portfolio template, page 2 of 2: Budget and risks, drawn by BIcraft's renderer" width="100%"><br><sub>2. Budget and risks</sub></td>
  </tr>
</table>

```sh
bicraft-cli run --cmd 'template.new={"id": "project-portfolio", "lang": "en"}' --cmd 'file.save_as={"path": "Portfolio.pbip"}'
```

<a id="support"></a>

### Customer support

Operations · `support` · Service levels by priority and channel, the open queue and each agent's workload.

<table>
  <tr>
    <td width="50%" align="center"><img src="images/templates/support-1.png" alt="Customer support template, page 1 of 2: Service levels, drawn by BIcraft's renderer" width="100%"><br><sub>1. Service levels</sub></td>
    <td width="50%" align="center"><img src="images/templates/support-2.png" alt="Customer support template, page 2 of 2: Queue and team, drawn by BIcraft's renderer" width="100%"><br><sub>2. Queue and team</sub></td>
  </tr>
</table>

```sh
bicraft-cli run --cmd 'template.new={"id": "support", "lang": "en"}' --cmd 'file.save_as={"path": "Support.pbip"}'
```

<a id="people-analytics"></a>

### People analytics

People · `people-analytics` · Headcount, hires and leavers by team, attrition and why people leave.

<table>
  <tr>
    <td width="50%" align="center"><img src="images/templates/people-analytics-1.png" alt="People analytics template, page 1 of 2: Our people, drawn by BIcraft's renderer" width="100%"><br><sub>1. Our people</sub></td>
    <td width="50%" align="center"><img src="images/templates/people-analytics-2.png" alt="People analytics template, page 2 of 2: Why people leave, drawn by BIcraft's renderer" width="100%"><br><sub>2. Why people leave</sub></td>
  </tr>
</table>

```sh
bicraft-cli run --cmd 'template.new={"id": "people-analytics", "lang": "en"}' --cmd 'file.save_as={"path": "People.pbip"}'
```

<a id="care"></a>

### Hospital operations

Public and non-profit · `care` · Emergency arrivals and waits against the four-hour standard, bed occupancy and discharges.

<table>
  <tr>
    <td width="50%" align="center"><img src="images/templates/care-1.png" alt="Hospital operations template, page 1 of 2: Emergency, drawn by BIcraft's renderer" width="100%"><br><sub>1. Emergency</sub></td>
    <td width="50%" align="center"><img src="images/templates/care-2.png" alt="Hospital operations template, page 2 of 2: Beds and flow, drawn by BIcraft's renderer" width="100%"><br><sub>2. Beds and flow</sub></td>
  </tr>
</table>

```sh
bicraft-cli run --cmd 'template.new={"id": "care", "lang": "en"}' --cmd 'file.save_as={"path": "Hospital.pbip"}'
```

<a id="charity"></a>

### Donations and grants

Public and non-profit · `charity` · Gifts and donors by channel, grants in the pipeline and income by fund.

<table>
  <tr>
    <td width="50%" align="center"><img src="images/templates/charity-1.png" alt="Donations and grants template, page 1 of 2: Donations, drawn by BIcraft's renderer" width="100%"><br><sub>1. Donations</sub></td>
    <td width="50%" align="center"><img src="images/templates/charity-2.png" alt="Donations and grants template, page 2 of 2: Grants and funds, drawn by BIcraft's renderer" width="100%"><br><sub>2. Grants and funds</sub></td>
  </tr>
</table>

```sh
bicraft-cli run --cmd 'template.new={"id": "charity", "lang": "en"}' --cmd 'file.save_as={"path": "Charity.pbip"}'
```

<a id="inspiration"></a>

### Inspiration

Ideas · `inspiration` · Every visual in its variants, by the question it answers: copy the one you like into your report.

One page for each visual, BIcraft's own and Power BI's, with three to five variants side by side, each page in a style of its own; a page in each ready [visual identity](formats/visual-identity.md); and a contents page by question.
Its pages, and how to take a variant into your report with your own fields: [inspiration.md](inspiration.md).

```sh
bicraft-cli run --cmd 'template.new={"id": "inspiration", "lang": "en"}' --cmd 'file.save_as={"path": "Inspiration.pbip"}'
```
