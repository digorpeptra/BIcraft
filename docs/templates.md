# Report templates

Nineteen finished reports, in English and French, and [a report to take ideas from](inspiration.md). Each has pages,
measures, a theme and invented data that ends last month, so you see at once what you will get.

- [Use one](#use-one)
- [Put your own data in it](#put-your-own-data-in-it)
- [Gallery](#gallery)
- [Limits](#limits)

| Id | Category | English name |
|---|---|---|
| [`coffee`](#coffee) | Showcase | From the farm to the cup |
| [`city-air`](#city-air) | Showcase | City air |
| [`marathon`](#marathon) | Showcase | Marathon |
| [`museum`](#museum) | Showcase | A museum’s season |
| [`annual-letter`](#annual-letter) | Showcase | Letter to shareholders |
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

- The templates, those of the showcase and Inspiration apart, have a look of their own, made for a light page (Plant and SaaS
  metrics for a dark one): the page's ground is a picture, and the texts keep their colours. Under a dark theme, or turned from right to left, some of these texts are hard to read or stand apart from what they name.
  Take a template for its look, and **Design › Customize current theme** for its chart colours.
- The dates move by whole months, weeks or years, so that each comparison stays right: the data can end some days
  before the end of last month.
- The templates and Inspiration were opened in Power BI Desktop, but for Cash and receivables. Those outside the showcase were not
  opened again since a last change to their look. In the showcase, some text boxes sit a little low there.

How a template is written, and how to add one: [templates, for developers](dev/templates.md).

## Gallery

The first five put BIcraft's own visuals forward, and have a phone layout. Every page in English, drawn by BIcraft with invented data. Each block ends with the command that makes it a project;
`"lang": "fr"` gives the French one.

<a id="coffee"></a>

### From the farm to the cup

Showcase · `coffee` · Coffee from eight countries: where it comes from, what is lost on the way and what it tastes of.

<table>
  <tr>
    <td width="33%" align="center"><img src="images/templates/coffee-1.png" alt="From the farm to the cup template, page 1 of 3: Where from, drawn by BIcraft's renderer" width="100%"><br><sub>1. Where from</sub></td>
    <td width="33%" align="center"><img src="images/templates/coffee-2.png" alt="From the farm to the cup template, page 2 of 3: What is lost, drawn by BIcraft's renderer" width="100%"><br><sub>2. What is lost</sub></td>
    <td width="33%" align="center"><img src="images/templates/coffee-3.png" alt="From the farm to the cup template, page 3 of 3: What it tastes of, drawn by BIcraft's renderer" width="100%"><br><sub>3. What it tastes of</sub></td>
  </tr>
</table>

[On a phone](images/templates/coffee-phone.png)

```sh
bicraft-cli run --cmd 'template.new={"id": "coffee", "lang": "en"}' --cmd 'file.save_as={"path": "Coffee.pbip"}'
```

<a id="city-air"></a>

### City air

Showcase · `city-air` · A year of a city’s air: the good days, the bad ones, and what the wind and the cold do to it.

<table>
  <tr>
    <td width="33%" align="center"><img src="images/templates/city-air-1.png" alt="City air template, page 1 of 3: The year, drawn by BIcraft's renderer" width="100%"><br><sub>1. The year</sub></td>
    <td width="33%" align="center"><img src="images/templates/city-air-2.png" alt="City air template, page 2 of 3: The bad days, drawn by BIcraft's renderer" width="100%"><br><sub>2. The bad days</sub></td>
    <td width="33%" align="center"><img src="images/templates/city-air-3.png" alt="City air template, page 3 of 3: Why, drawn by BIcraft's renderer" width="100%"><br><sub>3. Why</sub></td>
  </tr>
</table>

[On a phone](images/templates/city-air-phone.png)

```sh
bicraft-cli run --cmd 'template.new={"id": "city-air", "lang": "en"}' --cmd 'file.save_as={"path": "CityAir.pbip"}'
```

<a id="marathon"></a>

### Marathon

Showcase · `marathon` · Forty thousand runners in one morning: the finish minute by minute, the wall and the districts.

<table>
  <tr>
    <td width="33%" align="center"><img src="images/templates/marathon-1.png" alt="Marathon template, page 1 of 3: The finish, drawn by BIcraft's renderer" width="100%"><br><sub>1. The finish</sub></td>
    <td width="33%" align="center"><img src="images/templates/marathon-2.png" alt="Marathon template, page 2 of 3: The road, drawn by BIcraft's renderer" width="100%"><br><sub>2. The road</sub></td>
    <td width="33%" align="center"><img src="images/templates/marathon-3.png" alt="Marathon template, page 3 of 3: The city, drawn by BIcraft's renderer" width="100%"><br><sub>3. The city</sub></td>
  </tr>
</table>

[On a phone](images/templates/marathon-phone.png)

```sh
bicraft-cli run --cmd 'template.new={"id": "marathon", "lang": "en"}' --cmd 'file.save_as={"path": "Marathon.pbip"}'
```

<a id="museum"></a>

### A museum’s season

Showcase · `museum` · Four exhibitions of a museum: who came, for which one, who came back, and the people behind.

<table>
  <tr>
    <td width="33%" align="center"><img src="images/templates/museum-1.png" alt="A museum’s season template, page 1 of 3: The visits, drawn by BIcraft's renderer" width="100%"><br><sub>1. The visits</sub></td>
    <td width="33%" align="center"><img src="images/templates/museum-2.png" alt="A museum’s season template, page 2 of 3: The return, drawn by BIcraft's renderer" width="100%"><br><sub>2. The return</sub></td>
    <td width="33%" align="center"><img src="images/templates/museum-3.png" alt="A museum’s season template, page 3 of 3: The house, drawn by BIcraft's renderer" width="100%"><br><sub>3. The house</sub></td>
  </tr>
</table>

[On a phone](images/templates/museum-phone.png)

```sh
bicraft-cli run --cmd 'template.new={"id": "museum", "lang": "en"}' --cmd 'file.save_as={"path": "Museum.pbip"}'
```

<a id="annual-letter"></a>

### Letter to shareholders

Showcase · `annual-letter` · The year of a company told to those who own it: the result step by step, the regions, the dividend.

<table>
  <tr>
    <td width="33%" align="center"><img src="images/templates/annual-letter-1.png" alt="Letter to shareholders template, page 1 of 3: The result, drawn by BIcraft's renderer" width="100%"><br><sub>1. The result</sub></td>
    <td width="33%" align="center"><img src="images/templates/annual-letter-2.png" alt="Letter to shareholders template, page 2 of 3: The regions, drawn by BIcraft's renderer" width="100%"><br><sub>2. The regions</sub></td>
    <td width="33%" align="center"><img src="images/templates/annual-letter-3.png" alt="Letter to shareholders template, page 3 of 3: The dividend, drawn by BIcraft's renderer" width="100%"><br><sub>3. The dividend</sub></td>
  </tr>
</table>

[On a phone](images/templates/annual-letter-phone.png)

```sh
bicraft-cli run --cmd 'template.new={"id": "annual-letter", "lang": "en"}' --cmd 'file.save_as={"path": "AnnualLetter.pbip"}'
```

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
