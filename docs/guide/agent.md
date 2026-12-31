# Have an agent build a report

A coding agent, such as Claude Code or Codex, can work with BIcraft: you describe the report, it builds it
through the same commands as the app's buttons, and you check the result.

![The report built through BIcraft for the request below](../images/guide/agent.png)

## Connect the agent, once

This shows what would be written in the settings of the agents found on your computer:

```sh
bicraft-cli setup --dry-run
```

Run it again without `--dry-run` to write it, then restart the agent. [Setup](../agents/mcp.md#connect) lists the
agents it knows and what to write for another one.

## Ask

Start the agent in the folder that holds [orders.csv](data/orders.csv). Say where the data is, what you want
to see, and how you will judge the result:

```text
With BIcraft, make a report from orders.csv and save it as Agent.pbip.
One page: a line chart of sales by month against the same month last year,
and under it a matrix of sales by category and store.
Check the model and the report, then render the page and look at it before you say it is done.
```

A good request names the measures in the words of your business ("sales are the sum of Amount, tax
excluded"). The agent cannot guess such a rule, and a wrong one gives a page that looks right.

## Check

1. Open `Agent.pbip` in the app and click **Home › Refresh**.
2. Click **Problems** at the bottom of the window: the list should be empty.
3. Right-click each measure in the **Data** pane and choose **Show lineage** to read its formula and where
   its columns come from.
4. Compare one total with a figure you already know.

To let an agent change a report you care about, keep a copy first and [compare the two
versions](compare.md) after.

The agent runs on your computer with your rights, and BIcraft gives it the files it names. What it reads
goes to the company that runs the agent's model: do not point it at data you may not share.
