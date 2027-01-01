# Unified Distributed Cognitive Memory

`DistributedCognitiveMemory` in `amplihack-hive` combines an agent's local
facts with facts from a `DistributedHiveGraph`. The graph's default transport,
`LocalShardTransport`, queries shards in the same process.

## Storing a fact

`store_fact` saves the fact locally before considering it for promotion to
the hive. A positive `quality_threshold` filters promotions by the quality of
the content and concept. A fact below that threshold stays available to the
agent that stored it.

## Retrieving facts

| Operation | Sources and query |
| --- | --- |
| `search_facts(query, limit, min_confidence)` | Search local content and query the hive with the same text. The proxy ignores `min_confidence`. |
| `get_all_facts(limit)` | Combine local facts with the results of an empty query to the hive. |
| `search_by_concept(keywords, limit)` | Join up to ten keywords with spaces and call `search_facts`. |
| `retrieve_by_entity(entity_name, limit)` | Search both sources using the entity name as text. |

The graph asks its router which shards to query and merges their ranked
results. The proxy then combines local and hive results, keeping the local
copy when both contain the same text. It sorts by relevance, breaks ties by
content and returns at most `limit` facts. An empty query gives every result
the same score.

If the graph cannot lock the router, it returns an empty list. A caller can
therefore receive local matches alone even when the hive holds matching facts.
