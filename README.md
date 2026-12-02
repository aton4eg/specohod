# A set of utilities for covering Rust projects with precise specification layer

* `bb_reviewer` is under development extractor of semantics of a change (merge request in example)

* `stage1_static_extractor` builds metadata for each `.rs` file — a list of dependencies in `.deps.json` and a set of public interfaces in `.facts.json`. Extraction works over code with expanded macro and filtered out blocks of inactive built-in attributes.
You can manipulate attributes with your toml file which gets parsed by the tool. 

* `stage2_annotate` builds a dependency graph and, traversing from leaves via topological sorting, invokes an LLM to generate a specification. 
  The context consists of: 
    *   The `.rs` file code, 
    *   the `facts.json` of its dependencies, 
    *   and the specifications of its dependencies. 

    Cycles in the graph are handled by a double traversal of the cycle: during the first pass, preliminary specifications with assumptions are built, and during the second pass the assumptions are resolved.
    Additionally, a separate folder contains prompts for Kilocode so that it can start perceiving these specifications. 
    The prompts should replace the system prompts for the roles.

## Example `stage1_static_extractor` run
`cargo run --release -- --manifest /path/to/your/rust/project/Cargo.toml`

## Example `stage2_annotate` run
`cargo run --release -- --root /path/to/your/rust/project --api-key <your_api_key> --api-base <your_api_address> --model <your_model>`

## Notes

Prompt paths can also be customized. Defaults all look in the `prompts` folder.

The `kilocode_prompts` directory contains system prompts for Kilocode roles. When applying to your own project, adjust the base project directory in the prompt.

After coverage to continue work, I recommend creating guidebooks for each crate and than merge it into a project guidebook. Project guidebook should be kept in the project root and pushed to everu request to an agent to fullfill it with basic context.

By default `stage2_annotate` is configured for ~200k token window with temperature 0.0.

Tool also supports `incremental` mode which tracks changed source files and recirsively rebuilds specs for it and all it's consumers.

Tool also supports `incremental-economy` mode which tracks changed source files and rebuilds the only specs impacted by the change.

Typical workflow is the following:
1. extract interfaces with stage1_static_extractor
2. make full coverage with stage2_annotate
3. make changes to source files
4. extract interfacts with stage1_static_extractor
5. ask to adjust coverage with stage2_annotate --incremental-economy


Use cases

- You can build doc over all the project using the specifications
- If you cut out comments with comment-stripper you can run comment verification over comments and code+specs. Consistent and correct comments are critical for LLM usage over code
- Race condition checker. Race conditions get checked much better over plain code (no code execution!). Just point out the suspicious place and entity, attach project's guidebook and ask to check correctness. I recommend run the check over code with correct comments or no comments at all (cut with comment-stripper).

Nobody checked the tool over Antropic/OpenAI LLM's yet. I did some benchmarking over GLM and Deepseek LLM families with Kilocode harness + my system prompt system_prompt_ask + the specifications + guidebooks + plain code (no code execution and comments removed with comment-stripper).
