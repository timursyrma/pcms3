// Passes pretests, fails system test 3: the sum does not fit in 32 bits.
#include <iostream>
int main() { long long a, b; std::cin >> a >> b; std::cout << (int)(a + b) << "\n"; }
