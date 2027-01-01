1. Use concise, technical test names that identify the behavior under test and include only conditions that distinguish the case.
    Bad: when_a_user_tries_to_sign_in_with_an_expired_token_the_request_is_denied
    Good: sign_in_rejects_expired_token
2. Keep comments brief and reserve them for non-obvious intent or constraints. Tell the user directly about any shortcuts, limitations, or unfinished work. Only write comments if STRICTLY necessary.
3. Write tests that fail on plausible regressions. Assert observable behavior against an expected result derived independently of the code under test.